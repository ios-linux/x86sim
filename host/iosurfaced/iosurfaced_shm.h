#pragma once

// x86Sim: shared-memory IOSurface control plane between iosurfaced and libsimshim.
// Hot IOSurface XPC methods (Lock when GPU-idle, Unlock, GetPlaneState, BindAccel,
// NeedsBindAccelerator, SetPurgeable, UseCount/IsInUse, CategoryUseCount, SignalEvent,
// GetYCbCrMatrix) are served in-process via C11 atomics + seqlock, bypassing Mach/XPC
// round-trips through darlingserver and iosurfaced. Lifecycle and metadata methods
// (Create/Lookup/Release/CreateMachPort/Values/BulkAttachments) and GPU-busy sync Locks
// continue through iosurfaced XPC using the same atomic counters as single source of truth.

#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#define IOSURF_PENDING_PATH "/private/tmp/x86sim-iosurface-pending"
#define IOSURF_PENDING_N 65536u
#define kIOSurfaceLockAvoidSync 2u

#define IOSURF_SHM_PATH "/private/tmp/x86sim-iosurface-shm"
#define IOSURF_SHM_MAGIC 0x58384953u /* 'X8IS' */
#define IOSURF_SHM_VERSION 1u
#define IOSURF_SHM_SLOTS 4096u
#define IOSURF_SHM_MASK (IOSURF_SHM_SLOTS - 1u)
#define IOSURF_MAXPLANES 20u

#pragma pack(push, 1)
typedef struct {
	uint32_t zero, id, allocSize, width, height, bytesPerRow, offset, pixelFormat, cacheMode, planeCount;
	uint32_t bytesPerElement, elementWidth, elementHeight, seed, subsampling;
	uint8_t flags;
	uint64_t traceID;
	uint8_t pad[3];
} SurfaceState;
typedef struct {
	uint16_t zero, index;
	uint32_t width, height, offset, bytesPerRow, size;
	uint32_t extended[4];
	uint16_t bytesPerElement;
	uint8_t elementWidth, elementHeight, ncomp;
	uint8_t depth[4], bitoff[4], name[4], type[4], range[4];
	uint8_t pad[7];
} PlaneState;
#pragma pack(pop)
_Static_assert(sizeof(SurfaceState) == 0x48, "SurfaceState");
_Static_assert(sizeof(PlaneState) == 0x48, "PlaneState");

typedef struct {
	_Atomic uint32_t seq;       // even = stable, odd = writer in progress
	_Atomic uint32_t alive;     // 1 = live, 0 = unused/freed
	uint32_t sid;
	_Atomic uint32_t seed;
	_Atomic uint32_t useCount;
	_Atomic uint32_t catUse[16];
	_Atomic uint32_t yuvMatrix;
	SurfaceState st;
	PlaneState planes[IOSURF_MAXPLANES];
} IosurfShmSlot;

typedef struct {
	_Atomic uint32_t magic;
	uint32_t version;
	uint32_t slotCount;
	uint32_t reserved;
	IosurfShmSlot slots[IOSURF_SHM_SLOTS];
} IosurfShmTable;

static inline PlaneState iosurf_shm_plane_for(const SurfaceState* st, const PlaneState* planes, uint32_t i) {
	if (st->planeCount) return planes[i];
	PlaneState p;
	memset(&p, 0, sizeof p);
	p.width = st->width;
	p.height = st->height;
	p.offset = st->offset;
	p.bytesPerRow = st->bytesPerRow;
	p.size = st->allocSize - st->offset;
	p.bytesPerElement = (uint16_t)st->bytesPerElement;
	p.elementWidth = (uint8_t)st->elementWidth;
	p.elementHeight = (uint8_t)st->elementHeight;
	return p;
}

static inline bool iosurf_shm_dec_sat(_Atomic uint32_t* v) {
	uint32_t cur = atomic_load_explicit(v, memory_order_acquire);
	while (cur > 0) {
		if (atomic_compare_exchange_weak_explicit(v, &cur, cur - 1, memory_order_acq_rel, memory_order_acquire))
			return true;
	}
	return false;
}

// Called only on iosurfaced's serial main queue. Returns NULL if shm is unavailable or
// if the hash slot is still occupied by an older live surface (in which case that surface
// transparently uses normal XPC).
static inline IosurfShmSlot* iosurf_shm_publish(
	IosurfShmTable* tbl,
	uint32_t sid,
	const SurfaceState* st,
	const PlaneState* planes,
	uint32_t yuvMatrix
) {
	if (!tbl || sid == 0) return NULL;
	IosurfShmSlot* slot = &tbl->slots[sid & IOSURF_SHM_MASK];
	if (atomic_load_explicit(&slot->alive, memory_order_relaxed) != 0) return NULL;
	uint32_t s0 = atomic_load_explicit(&slot->seq, memory_order_relaxed);
	atomic_store_explicit(&slot->seq, s0 + 1u, memory_order_release);
	slot->sid = sid;
	slot->st = *st;
	uint32_t np = st->planeCount <= IOSURF_MAXPLANES ? st->planeCount : IOSURF_MAXPLANES;
	if (np > 0 && planes) memcpy(slot->planes, planes, np * sizeof(PlaneState));
	atomic_store_explicit(&slot->seed, st->seed, memory_order_relaxed);
	atomic_store_explicit(&slot->useCount, 0u, memory_order_relaxed);
	for (uint32_t i = 0; i < 16; i++) atomic_store_explicit(&slot->catUse[i], 0u, memory_order_relaxed);
	atomic_store_explicit(&slot->yuvMatrix, yuvMatrix, memory_order_relaxed);
	atomic_store_explicit(&slot->alive, 1u, memory_order_release);
	atomic_store_explicit(&slot->seq, s0 + 2u, memory_order_release);
	return slot;
}

static inline void iosurf_shm_unpublish(IosurfShmSlot* slot) {
	if (!slot) return;
	uint32_t s0 = atomic_load_explicit(&slot->seq, memory_order_relaxed);
	atomic_store_explicit(&slot->seq, s0 + 1u, memory_order_release);
	atomic_store_explicit(&slot->alive, 0u, memory_order_release);
	slot->sid = 0;
	atomic_store_explicit(&slot->seq, s0 + 2u, memory_order_release);
}

// Seqlocked snapshot read for client fast-path. If planeIndex >= 0, also validates and
// fills *outPlane. Returns the live slot pointer and its observed even seq on success,
// or NULL on miss/invalid plane/contention (caller falls back to XPC).
static inline IosurfShmSlot* iosurf_shm_read_snapshot(
	IosurfShmTable* tbl,
	uint32_t sid,
	SurfaceState* outSt,
	int planeIndex,
	PlaneState* outPlane,
	uint32_t* outSeq
) {
	if (!tbl || sid == 0) return NULL;
	IosurfShmSlot* slot = &tbl->slots[sid & IOSURF_SHM_MASK];
	for (int attempt = 0; attempt < 4; attempt++) {
		uint32_t s1 = atomic_load_explicit(&slot->seq, memory_order_acquire);
		if (s1 & 1u) continue;
		if (atomic_load_explicit(&slot->alive, memory_order_acquire) == 0) return NULL;
		if (slot->sid != sid) return NULL;
		SurfaceState st = slot->st;
		st.seed = atomic_load_explicit(&slot->seed, memory_order_acquire);
		PlaneState pl;
		bool planeOk = true;
		if (planeIndex >= 0) {
			uint32_t pi = (uint32_t)planeIndex;
			if (pi >= IOSURF_MAXPLANES || (st.planeCount ? pi >= st.planeCount : pi != 0)) {
				planeOk = false;
			} else {
				pl = iosurf_shm_plane_for(&st, slot->planes, pi);
			}
		}
		atomic_thread_fence(memory_order_acquire);
		uint32_t s2 = atomic_load_explicit(&slot->seq, memory_order_acquire);
		if (s1 == s2) {
			if (!planeOk) return NULL;
			if (outSt) *outSt = st;
			if (planeIndex >= 0 && outPlane) *outPlane = pl;
			if (outSeq) *outSeq = s1;
			return slot;
		}
	}
	return NULL;
}
