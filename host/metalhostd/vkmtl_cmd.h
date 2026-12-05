// Command lists of VKMTL_CB_COMMIT and request payloads, built in place (little-endian, as on the wire).
#ifndef VKMTL_CMD_H
#define VKMTL_CMD_H
#include "vkmtl_proto.h"
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct { char* p; size_t n, cap; } wbuf;

// n (> 0) more bytes at the end of b, grown as needed, for the caller to fill in place.
static inline char* wb_reserve(wbuf* b, size_t n) {
	if (b->n + n > b->cap) {
		size_t cap = (b->n + n) * 2 + 64;
		char* p = realloc(b->p, cap);
		if (!p) abort();
		b->p = p; b->cap = cap;
	}
	char* w = b->p + b->n;
	b->n += n;
	return w;
}
static inline void wb_put(wbuf* b, const void* v, size_t n) { if (n) memcpy(wb_reserve(b, n), v, n); }
static inline void wb_u32(wbuf* b, uint32_t v) { wb_put(b, &v, 4); }
static inline void wb_u64(wbuf* b, uint64_t v) { wb_put(b, &v, 8); }

// Appends one command {u32 kind, u32 size, prefix, body}: its space is reserved once and the fixed fields (prefix)
// and the caller's bytes (body) are copied straight into it, with no intermediate buffer. -1 (nothing appended) when
// prefix and body would not fit the u32 size.
static inline int wb_cmd(wbuf* b, uint32_t kind, const void* prefix, uint32_t prefix_size, const void* body, size_t body_size) {
	if (body_size > UINT32_MAX - prefix_size) return -1;
	uint32_t size = prefix_size + (uint32_t)body_size;
	char* w = wb_reserve(b, 8 + (size_t)size);
	memcpy(w, &kind, 4);
	memcpy(w + 4, &size, 4);
	if (prefix_size) memcpy(w + 8, prefix, prefix_size);
	if (body_size) memcpy(w + 8 + prefix_size, body, body_size);
	return 0;
}

// x86Sim: a render pass recorded straight into its command buffer's list. Where the encoder begins, its C_RENDER_PASS
// command is reserved (the pass as known then) and its commands follow in place; at endEncoding the final pass (the
// store actions set late) goes over the reservation, found by offset since the list moves as it grows. There is no
// list of the pass's own to grow by realloc and then copy whole into the command buffer's.
typedef struct { size_t at; uint32_t count; } wb_pass;  // the C_RENDER_PASS command's offset; the list's count before it

// Reserves the C_RENDER_PASS command (pass_size bytes of pass) at the end of b, counted in *count.
static inline wb_pass wb_pass_open(wbuf* b, uint32_t* count, const void* pass, uint32_t pass_size) {
	wb_pass at = { b->n, *count };
	(void)wb_cmd(b, VKMTL_C_RENDER_PASS, pass, pass_size, NULL, 0);  // cannot fail: no body
	(*count)++;
	return at;
}
// The final pass over the reservation.
static inline void wb_pass_patch(wbuf* b, wb_pass at, const void* pass, uint32_t pass_size) {
	memcpy(b->p + at.at + 8, pass, pass_size);
}
// Takes the pass out of b (b and *count are as before wb_pass_open). Its commands (those after its C_RENDER_PASS) go to
// the end of out and their number onto *out_count; with out NULL they are dropped.
static inline void wb_pass_detach(wbuf* b, uint32_t* count, wb_pass at, uint32_t pass_size, wbuf* out, uint32_t* out_count) {
	size_t body = at.at + 8 + pass_size;
	if (out) {
		wb_put(out, b->p + body, b->n - body);
		*out_count += *count - at.count - 1;
	}
	b->n = at.at;
	*count = at.count;
}

// x86Sim: the last few distinct objects a command buffer kept for its commands (VKMTLCommandBuffer _keep). Apps bind the
// same pipeline, buffers and textures draw after draw, and each bind put the object in _keep once more: a retain then, a
// release at completion and one more entry for -vkSend to walk. p is never NULL.
#define WB_RECENT 8
typedef struct { const void* p[WB_RECENT]; uint32_t next; } wb_recent;

// 1 when p is among the last noted (nothing changes); otherwise p is noted over the oldest and the answer is 0.
static inline int wb_recent_note(wb_recent* r, const void* p) {
	for (uint32_t i = 0; i < WB_RECENT; i++)
		if (r->p[i] == p) return 1;
	r->p[r->next] = p;
	r->next = (r->next + 1) % WB_RECENT;
	return 0;
}
static inline void wb_recent_clear(wb_recent* r) { memset(r, 0, sizeof(*r)); }

// x86Sim: bounded per-queue LIFO pool of wbuf allocations for VKMTLCommandBuffer _cmds.
// Reuses command-list backing storage across frames instead of realloc-chaining from zero and freeing on every CB.
// Buffers larger than WB_POOL_MAX_CAP are freed rather than retained so a one-off huge CB cannot pin memory.
#define WB_POOL_MAX     8u
#define WB_POOL_MAX_CAP ((size_t)256 * 1024)

typedef struct {
	wbuf slots[WB_POOL_MAX];
	uint32_t count;
} wb_pool;

static inline void wb_pool_init(wb_pool* pool) { memset(pool, 0, sizeof(*pool)); }

// Pops a reusable buffer (length reset to 0, capacity preserved), or returns an empty wbuf {NULL, 0, 0}.
static inline wbuf wb_pool_take(wb_pool* pool) {
	if (pool->count == 0) {
		wbuf empty = { NULL, 0, 0 };
		return empty;
	}
	wbuf b = pool->slots[--pool->count];
	pool->slots[pool->count] = (wbuf){ NULL, 0, 0 };
	b.n = 0;
	return b;
}

// Returns b's backing buffer to the pool if non-NULL, within WB_POOL_MAX_CAP, and space remains; otherwise frees it.
// Always zeroes *b so the caller cannot double-free or alias pooled storage.
static inline void wb_pool_put(wb_pool* pool, wbuf* b) {
	if (b->p) {
		if (b->cap > 0 && b->cap <= WB_POOL_MAX_CAP && pool->count < WB_POOL_MAX) {
			wbuf kept = { b->p, 0, b->cap };
			pool->slots[pool->count++] = kept;
		} else {
			free(b->p);
		}
	}
	*b = (wbuf){ NULL, 0, 0 };
}

// Frees all pooled buffers (called from VKMTLCommandQueue -dealloc).
static inline void wb_pool_drain(wb_pool* pool) {
	for (uint32_t i = 0; i < pool->count; i++) {
		free(pool->slots[i].p);
		pool->slots[i] = (wbuf){ NULL, 0, 0 };
	}
	pool->count = 0;
}
#endif
