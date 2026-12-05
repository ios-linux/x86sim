// Private to iosurfaced.m. Creation and release both run on the IOSurface service's serial queue.
#include <sys/socket.h>
#include <sys/un.h>
#include <sys/time.h>
#include <unistd.h>
#include "vkmtl_proto.h"

static int gpuSocket = -1;
static uint64_t nextGPUObject = 1;
static bool incompatibleGPU;
static bool driverPitch;

static void disconnectGPU(void) {
	if (gpuSocket >= 0) close(gpuSocket);
	gpuSocket = -1;
}

static bool transferGPU(void* bytes, size_t length, bool sending) {
	char* p = bytes;
	while (length) {
		ssize_t n = sending ? write(gpuSocket, p, length) : read(gpuSocket, p, length);
		if (n < 0 && errno == EINTR) continue;
		if (n <= 0) return false;
		p += n;
		length -= n;
	}
	return true;
}

static bool sendGPU(uint32_t op, uint64_t sequence, void* body, uint32_t size) {
	vkmtl_hdr h = {op, size, sequence};
	return transferGPU(&h, sizeof(h), true) && transferGPU(body, size, true);
}

static bool connectGPU(void) {
	if (gpuSocket >= 0) return true;
	const char* path = getenv("X86SIM_MTLVK_SOCKET");
	if (!path || !*path || incompatibleGPU) return false;
	struct sockaddr_un addr = {0};
	addr.sun_family = AF_UNIX;
	if (snprintf(addr.sun_path, sizeof(addr.sun_path), "/Volumes/SystemRoot%s", path) >= (int)sizeof(addr.sun_path)) return false;
	gpuSocket = socket(AF_UNIX, SOCK_STREAM, 0);
	if (gpuSocket < 0) return false;
	int one = 1;
	struct timeval timeout = {.tv_sec = 1};
	if (setsockopt(gpuSocket, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof(one)) ||
	    setsockopt(gpuSocket, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout)) ||
	    setsockopt(gpuSocket, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout)) ||
	    connect(gpuSocket, (struct sockaddr*)&addr, sizeof(addr))) goto fail;
	uint32_t hello[] = {VKMTL_VERSION, (uint32_t)getpid()};
	vkmtl_hdr h;
	unsigned char data[4096];
	if (!sendGPU(VKMTL_HELLO, 1, hello, sizeof(hello)) || !transferGPU(&h, sizeof(h), false) ||
	    h.op != (VKMTL_HELLO | VKMTL_REPLY) || h.seq != 1 || h.size < 32 || h.size > sizeof(data) ||
	    !transferGPU(data, h.size, false)) goto fail;
	uint32_t nameSize, caps = 0;
	memcpy(&nameSize, data + 28, 4);
	if (h.size >= 36 && nameSize <= h.size - 36) memcpy(&caps, data + 32 + nameSize, 4);
	driverPitch = (caps & VKMTL_CAP_SURFACE_PITCH) != 0;
	if (caps & VKMTL_CAP_BROKER_SURFACE) return true;
	incompatibleGPU = true;
fail:
	disconnectGPU();
	return false;
}

static void releaseGPU(uint64_t id) {
	if (id && gpuSocket >= 0 && !sendGPU(VKMTL_OBJ_DEL, 0, &id, sizeof(id))) disconnectGPU();
}

// recvmsg must consume the first byte of the reply. A plain read there discards SCM_RIGHTS.
static bool receivePlane(uint64_t id, int* fd, int32_t* status, uint32_t* pitch) {
	vkmtl_hdr h;
	struct iovec iov = {&h, sizeof(h)};
	union { struct cmsghdr align; char bytes[CMSG_SPACE(sizeof(int) * 4)]; } control;
	struct msghdr msg = {0};
	msg.msg_iov = &iov;
	msg.msg_iovlen = 1;
	msg.msg_control = control.bytes;
	msg.msg_controllen = sizeof(control.bytes);
	ssize_t n;
	do { n = recvmsg(gpuSocket, &msg, 0); } while (n < 0 && errno == EINTR);
	if (n <= 0) return false;
	bool valid = !(msg.msg_flags & MSG_CTRUNC);
	for (struct cmsghdr* c = CMSG_FIRSTHDR(&msg); c; c = CMSG_NXTHDR(&msg, c)) {
		if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS || c->cmsg_len < CMSG_LEN(0)) {
			valid = false;
			continue;
		}
		size_t count = (c->cmsg_len - CMSG_LEN(0)) / sizeof(int);
		for (size_t i = 0; i < count; ++i) {
			int received;
			memcpy(&received, (char*)CMSG_DATA(c) + i * sizeof(int), sizeof(int));
			if (*fd < 0) *fd = received;
			else { close(received); valid = false; }
		}
	}
	uint32_t reply[4];
	if (!valid || !transferGPU((char*)&h + n, sizeof(h) - n, false) ||
	    h.op != (VKMTL_TEX_ALLOC_SURFACE | VKMTL_REPLY) || h.seq != id ||
	    h.size != sizeof(reply) || !transferGPU(reply, sizeof(reply), false)) return false;
	memcpy(status, reply, sizeof(*status));
	*pitch = reply[1];
	return (*status == 0) == (*fd >= 0);
}

extern int broker_syscall(int, ...) __asm("_syscall");

// Verify that the MemoryObject actually exports this file, including any page-rounded tail.
// Some Darling mappings are snapshots or are moved into a new file on first Mach sharing.
static bool sameBacking(xpc_object_t memory, int fd, size_t bytes) {
	void* alias = NULL;
	size_t length = xpc_shmem_map(memory, &alias);
	if (!length) return false;
	uint64_t offset = 0;
	uint32_t shared = 0;
	int other = length == bytes ? broker_syscall(599, (uint64_t)(uintptr_t)alias, (uint64_t)bytes, &offset, &shared) : -1;
	struct stat a, b;
	bool same = other >= 0 && shared && !offset && !fstat(fd, &a) && !fstat(other, &b) &&
	    a.st_dev == b.st_dev && a.st_ino == b.st_ino;
	if (other >= 0) close(other);
	munmap(alias, length);
	return same;
}

static bool allocateGPUPlane(Surf* s, uint64_t logical, bool implicitPitch, bool fixedSize) {
	SurfaceState* st = &s->st;
	uint32_t format = st->pixelFormat == 'BGRA' ? 80 : st->pixelFormat == 'RGBA' ? 70 : 0;
	uint64_t span = (uint64_t)st->bytesPerRow * st->height;
	if (!format || !st->width || !st->height || st->planeCount || st->offset || st->bytesPerElement != 4 ||
	    st->elementWidth != 1 || st->elementHeight != 1 ||
	    st->bytesPerRow < (uint64_t)st->width * st->bytesPerElement || st->bytesPerRow % st->bytesPerElement ||
	    logical > UINT32_MAX || !connectGPU()) return false;
	bool negotiate = implicitPitch && driverPitch;
	if (!negotiate && (logical < span || logical - span >= (size_t)getpagesize())) return false;
	// llvmpipe lays out an uncompressed 2D image in four-row raster blocks.
	// Reserve its final partial block before publication. IOSurfaceAllocSize
	// and the buffer exposed to the client still describe the logical bytes.
	size_t mapped = s->mapsize;
	uint64_t pg = (size_t)getpagesize();
	uint64_t extraRows = (4u - st->height % 4u) % 4u;
	uint64_t imageBytes = span + extraRows * st->bytesPerRow;
	uint64_t padded = (imageBytes + pg - 1) & ~(pg - 1);
	// Respect the broker's maximum buffer length and mapped-tail limit.
	if (padded > mapped && padded <= (1ull << 31) && padded - logical < 65536)
		mapped = (size_t)padded;
	uint64_t id = nextGPUObject++;
	struct { uint64_t id; uint32_t w, h, format, usage; uint64_t pitch, logical, mapped; } request =
	    {id, st->width, st->height, format, 5, st->bytesPerRow, logical, mapped};
	if (negotiate) {
		request.pitch = request.mapped = 0;
		request.logical = fixedSize ? logical : 0;
	}
	uint32_t pitch = 0;
	int fd = -1;
	int32_t status = -1;
	if (!sendGPU(VKMTL_TEX_ALLOC_SURFACE, id, &request, sizeof(request)) || !receivePlane(id, &fd, &status, &pitch)) {
		if (fd >= 0) close(fd);
		disconnectGPU();
		return false;
	}
	if (status) return negotiate && allocateGPUPlane(s, logical, false, fixedSize);
	struct stat info;
	void* map = MAP_FAILED;
	bool valid = !fstat(fd, &info);
	if (negotiate) {
		uint64_t rows = (uint64_t)pitch * st->height;
		if (!fixedSize) logical = rows;
		valid = valid && pitch >= (uint64_t)st->width * 4 && !(pitch % 64) &&
		    logical >= rows && logical - rows < 65536 && logical <= INT32_MAX && info.st_size > 0 && (uint64_t)info.st_size >= logical &&
		    (uint64_t)info.st_size <= (1ull << 31) && (uint64_t)info.st_size - logical < 65536 &&
		    !(info.st_size % pg);
		if (valid) mapped = (size_t)info.st_size;
	}
	if (valid && info.st_size == (off_t)mapped)
		map = mmap(NULL, mapped, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	xpc_object_t memory = map == MAP_FAILED ? NULL : xpc_shmem_create(map, mapped);
	bool ok = memory && sameBacking(memory, fd, mapped);
	close(fd);
	if (!ok) {
		if (memory) xpc_release(memory);
		if (map != MAP_FAILED) munmap(map, mapped);
		releaseGPU(id);
		return false;
	}
	if (negotiate) {
		st->bytesPerRow = pitch;
		st->allocSize = (uint32_t)logical;
	}
	s->mapsize = mapped;
	s->mem = map;
	s->memory = memory;
	s->gpuObject = id;
	return true;
}
