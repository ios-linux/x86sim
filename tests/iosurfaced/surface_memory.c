// Exercise the production reply helper with a counted XPC export.
#include <assert.h>
#include <stdbool.h>
#include <stddef.h>
#include <string.h>

struct object {
	struct object* value;
};
typedef struct object* xpc_object_t;
typedef struct {
	void* mem;
	size_t mapsize;
	xpc_object_t memory;
} Surf;

static char pages[8192];
static struct object exported;
static unsigned creates;
static bool fail;

static xpc_object_t xpc_shmem_create(void* addr, size_t len) {
	assert(addr == pages && len == sizeof(pages));
	creates++;
	return fail ? NULL : &exported;
}

static void xpc_dictionary_set_value(xpc_object_t reply, const char* key, xpc_object_t value) {
	assert(strcmp(key, "MemoryObject") == 0);
	reply->value = value;
}

#include <stdlib.h>
#include "../../host/iosurfaced/iosurfaced_shm.h"
#include "../../host/iosurfaced/surface_memory.h"

static void test_iosurf_shm_control_plane(void) {
	IosurfShmTable* tbl = calloc(1, sizeof(IosurfShmTable));
	assert(tbl != NULL);
	tbl->version = IOSURF_SHM_VERSION;
	tbl->slotCount = IOSURF_SHM_SLOTS;
	atomic_store_explicit(&tbl->magic, IOSURF_SHM_MAGIC, memory_order_release);

	SurfaceState st = {0};
	st.id = 42;
	st.width = 804;
	st.height = 1748;
	st.bytesPerRow = 3328;
	st.allocSize = 3328 * 1748;
	st.bytesPerElement = 4;
	st.elementWidth = 1;
	st.elementHeight = 1;
	st.seed = 7;

	IosurfShmSlot* slot = iosurf_shm_publish(tbl, 42, &st, NULL, 3);
	assert(slot != NULL);

	SurfaceState snap = {0};
	PlaneState pl = {0};
	uint32_t seq = 0;
	assert(iosurf_shm_read_snapshot(tbl, 42, &snap, 0, &pl, &seq) == slot);
	assert(snap.id == 42 && snap.seed == 7 && pl.width == 804 && pl.bytesPerRow == 3328);
	// Out-of-bounds plane index on non-planar surface returns NULL (falls back to XPC).
	assert(iosurf_shm_read_snapshot(tbl, 42, &snap, 1, &pl, &seq) == NULL);

	// Atomic seed, useCount, and category useCount coherence + underflow saturation.
	atomic_fetch_add_explicit(&slot->seed, 1u, memory_order_acq_rel);
	assert(iosurf_shm_read_snapshot(tbl, 42, &snap, -1, NULL, &seq) == slot);
	assert(snap.seed == 8);
	assert(!iosurf_shm_dec_sat(&slot->useCount));
	atomic_fetch_add_explicit(&slot->catUse[2], 1u, memory_order_acq_rel);
	atomic_fetch_add_explicit(&slot->useCount, 1u, memory_order_acq_rel);
	assert(iosurf_shm_dec_sat(&slot->catUse[2]));
	assert(iosurf_shm_dec_sat(&slot->useCount));
	assert(atomic_load_explicit(&slot->useCount, memory_order_acquire) == 0);

	// Hash collision (sid + 4096) must leave older active surface untouched and return NULL.
	assert(iosurf_shm_is_alive(tbl, 42));
	assert(!iosurf_shm_is_alive(tbl, 9999));

	// Bulk attachments SHM cache: empty -> scalar -> fallback.
	IosurfBulkSnapshot bulk = {0};
	assert(iosurf_shm_read_bulk(tbl, 42, &snap, &bulk, &seq) == slot);
	assert(bulk.state == IOSURF_BULK_EMPTY && bulk.mask == 0);
	iosurf_shm_set_bulk_scalar(slot, 8, IOSURF_VAL_UINT64, 3);
	double gamma = 2.2;
	uint64_t gbits = 0;
	memcpy(&gbits, &gamma, sizeof gbits);
	iosurf_shm_set_bulk_scalar(slot, 3, IOSURF_VAL_DOUBLE, gbits);
	assert(iosurf_shm_read_bulk(tbl, 42, &snap, &bulk, &seq) == slot);
	assert(bulk.state == IOSURF_BULK_SCALAR);
	assert((bulk.mask & (1u << 8)) && bulk.kind[8] == IOSURF_VAL_UINT64 && bulk.val[8] == 3);
	assert((bulk.mask & (1u << 3)) && bulk.kind[3] == IOSURF_VAL_DOUBLE && bulk.val[3] == gbits);
	iosurf_shm_mark_bulk_fallback(slot);
	assert(iosurf_shm_read_bulk(tbl, 42, &snap, &bulk, &seq) == NULL);

	SurfaceState st2 = st;
	st2.id = 42 + IOSURF_SHM_SLOTS;
	assert(iosurf_shm_publish(tbl, st2.id, &st2, NULL, 0) == NULL);
	assert(iosurf_shm_read_snapshot(tbl, 42, &snap, -1, NULL, &seq) == slot);
	assert(iosurf_shm_read_snapshot(tbl, st2.id, &snap, -1, NULL, &seq) == NULL);

	// Unpublish clears slot and allows reuse by colliding ID.
	iosurf_shm_unpublish(slot);
	assert(!iosurf_shm_is_alive(tbl, 42));
	assert(iosurf_shm_read_snapshot(tbl, 42, &snap, -1, NULL, &seq) == NULL);
	IosurfShmSlot* slot2 = iosurf_shm_publish(tbl, st2.id, &st2, NULL, 1);
	assert(slot2 == slot);
	assert(iosurf_shm_read_snapshot(tbl, st2.id, &snap, -1, NULL, &seq) == slot2);
	free(tbl);
}

int main(void) {
	Surf s = { pages, sizeof(pages), NULL };
	struct object reply = {0};
	fail = true;
	assert(!putSurfaceMemory(&reply, &s));
	assert(!reply.value && !s.memory && creates == 1);

	fail = false;
	for (unsigned i = 0; i < 100; i++) {
		reply.value = NULL;
		assert(putSurfaceMemory(&reply, &s));
		assert(reply.value == &exported && s.memory == &exported);
	}
	assert(creates == 2);

	struct object brokered = {0};
	Surf gpu = { NULL, 0, &brokered };
	assert(putSurfaceMemory(&reply, &gpu));
	assert(reply.value == &brokered && creates == 2);

	test_iosurf_shm_control_plane();
	return 0;
}
