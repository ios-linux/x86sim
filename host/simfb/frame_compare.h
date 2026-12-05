#pragma once

#include <stdbool.h>
#include <stdint.h>
#include <string.h>

struct frame_probe {
	size_t offset, length;
};

// The caller has validated both spans. A stale probe (including after a resize)
// can only establish inequality. Equality always requires comparing every byte.
static bool same_frame(struct frame_probe* probe, const char* a, const char* b, size_t stride, uint32_t h) {
	size_t size = stride * h;
	if (probe->length && probe->offset < size && probe->length <= size - probe->offset &&
	    memcmp(a + probe->offset, b + probe->offset, probe->length)) return false;

	// Scrolls often change one of these rows even if the previous probe missed.
	enum { PROBES = 32, BLOCK = 64 * 1024 };
	if (h >= 2 * PROBES)
		for (uint32_t k = 0; k < PROBES; k++) {
			size_t row = (size_t)(2 * k + 1) * h / (2 * PROBES);
			size_t offset = row * stride;
			if (offset == probe->offset && stride == probe->length) continue;
			if (memcmp(a + offset, b + offset, stride)) {
				*probe = (struct frame_probe){ offset, stride };
				return false;
			}
		}

	// A caret or spinner between the sampled rows may animate in the same
	// region for many frames. Remember the first differing block for next time.
	for (size_t offset = 0; offset < size;) {
		size_t length = size - offset < BLOCK ? size - offset : BLOCK;
		if (memcmp(a + offset, b + offset, length)) {
			*probe = (struct frame_probe){ offset, length };
			return false;
		}
		offset += length;
	}
	return true;
}

// Update a reused ring slot from the locked surface. The destination may be
// several publications old (or contain zero pages after an idle trim).
static void update_frame_slot(char* dst, const char* src, size_t size) {
	enum { BLOCK = 4096 };
	unsigned dirty_run = 0;
	while (size) {
		size_t n = size < BLOCK ? size : BLOCK;
		if (memcmp(dst, src, n)) {
			// Stream a dense region, then look for unchanged pages again.
			if (++dirty_run == 4) {
				if (size > 16 * BLOCK) n = 16 * BLOCK;
				else n = size;
				dirty_run = 0;
			}
			memcpy(dst, src, n);
		} else {
			dirty_run = 0;
		}
		dst += n;
		src += n;
		size -= n;
	}
}
