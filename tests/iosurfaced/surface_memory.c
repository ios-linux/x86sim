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

#include "../../host/iosurfaced/surface_memory.h"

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
	return 0;
}
