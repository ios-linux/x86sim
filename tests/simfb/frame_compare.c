#include "../../host/simfb/frame_compare.h"
#include <assert.h>

int main(void) {
	// Padded rows and a partial final block. The last byte is outside all sampled rows.
	enum { STRIDE = 1088, HEIGHT = 129 };
	static char a[STRIDE * HEIGHT], b[sizeof(a)];
	struct frame_probe probe = {0};
	assert(same_frame(&probe, a, b, STRIDE, HEIGHT));
	const size_t edits[] = { sizeof(a) - 1, sizeof(a) - 2, STRIDE, 0, 65536, 65535 };
	for (size_t i = 0; i < sizeof(edits) / sizeof(*edits); i++) {
		size_t at = edits[i];
		b[at] = 1;
		assert(!same_frame(&probe, a, b, STRIDE, HEIGHT));
		assert(probe.offset <= at && at - probe.offset < probe.length);
		assert(!same_frame(&probe, a, b, STRIDE, HEIGHT));
		b[at] = 0;
		assert(same_frame(&probe, a, b, STRIDE, HEIGHT));
	}
	// Resizing can leave a hint extending past the end, or wholly outside it.
	for (size_t length = 1; length <= 16; length++) {
		probe = (struct frame_probe){ length - 1, 64 };
		assert(same_frame(&probe, a, b, length, 1));
		probe = (struct frame_probe){ sizeof(a), 1 };
		b[length - 1] = 1;
		assert(!same_frame(&probe, a, b, length, 1));
		b[length - 1] = 0;
	}
	return 0;
}
