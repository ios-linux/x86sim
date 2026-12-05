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
#endif
