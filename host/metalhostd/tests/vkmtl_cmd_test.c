// x86Sim: vkmtl_cmd.h's in-place render pass (wb_pass_*) and command-buffer keep ring (wb_recent_*), with any host C
// compiler (no Metal, no Objective-C), from the repository root:
//   cc -std=c11 -O1 -Wall -Wextra -Werror -I host/metalhostd -o "$TMPDIR/vkmtl_cmd_test" host/metalhostd/tests/vkmtl_cmd_test.c
//   "$TMPDIR/vkmtl_cmd_test"
#include "vkmtl_cmd.h"
#include <stdio.h>

static int failures;
#define CHECK(c) do { if (!(c)) { fprintf(stderr, "%s:%d: CHECK(%s) failed\n", __FILE__, __LINE__, #c); failures++; } } while (0)

// mtlvk's pass() reads MAX_COLOR + 2 attachment records of 80 bytes and 4 u64 (conn.rs summarize: rec = 80)
_Static_assert(sizeof(vkmtl_attachment) == 80 && sizeof(vkmtl_pass) == 832, "vkmtl_pass wire size");

static vkmtl_pass pass_with(uint32_t store) {
	vkmtl_pass p;
	memset(&p, 0, sizeof(p));
	p.color[0].texture = 0x51;
	p.color[0].loadAction = 2;
	p.color[0].storeAction = store;
	p.renderTargetWidth = 1206;
	p.renderTargetHeight = 2622;
	return p;
}

// n draws as a render encoder records them: a buffer, the draw's bytes (setVertexBytes:), the draw
static void draws(wbuf* b, uint32_t* count, uint32_t first, uint32_t n) {
	for (uint32_t i = first; i < first + n; i++) {
		struct { uint64_t b, o; uint32_t st, i; } buf = { 0x100 + i, 16u * i, 0, 1 };
		CHECK(wb_cmd(b, VKMTL_C_RE_BUFFER, &buf, sizeof(buf), NULL, 0) == 0);
		uint32_t pre[4] = { 0, 1, 12, 0 };
		const char k[12] = "constants!!";
		CHECK(wb_cmd(b, VKMTL_C_RE_BYTES, pre, sizeof(pre), k, sizeof(k)) == 0);
		uint32_t d[6] = { 3, 0, 6, 1, 0, 0 };
		CHECK(wb_cmd(b, VKMTL_C_RE_DRAW, d, sizeof(d), NULL, 0) == 0);
		*count += 3;
	}
}

// a command outside the pass (a blit, an event signal or wait): 16 bytes after its header
static void other(wbuf* b, uint32_t* count, uint32_t kind) {
	uint64_t c[2] = { 0xe0, kind };
	CHECK(wb_cmd(b, kind, c, sizeof(c), NULL, 0) == 0);
	(*count)++;
}

// what the encoder with a list of its own added at endEncoding: the final pass, that list, RE_END
static void end_with_list(wbuf* b, uint32_t* count, const vkmtl_pass* p, const wbuf* list, uint32_t listed) {
	CHECK(wb_cmd(b, VKMTL_C_RENDER_PASS, p, sizeof(*p), NULL, 0) == 0);
	wb_put(b, list->p, list->n);
	CHECK(wb_cmd(b, VKMTL_C_RE_END, NULL, 0, NULL, 0) == 0);
	*count += 1 + listed + 1;
}

static int same(const wbuf* a, uint32_t na, const wbuf* b, uint32_t nb) {
	return na == nb && a->n == b->n && memcmp(a->p, b->p, a->n) == 0;
}

// In place, the command buffer's list is byte for byte what the encoder's own list made of it, and the store action set
// after the draws is in the reserved C_RENDER_PASS though the list grew (and moved) under it meanwhile.
static void test_in_place_matches_own_list(void) {
	vkmtl_pass begun = pass_with(4 /* MTLStoreActionUnknown */), ended = pass_with(1 /* MTLStoreActionStore */);
	wbuf want = { NULL, 0, 0 }, list = { NULL, 0, 0 }, got = { NULL, 0, 0 };
	uint32_t nwant = 0, nlist = 0, ngot = 0;
	other(&want, &nwant, VKMTL_C_SIGNAL);
	draws(&list, &nlist, 0, 300);
	end_with_list(&want, &nwant, &ended, &list, nlist);
	other(&want, &nwant, VKMTL_C_WAIT);

	other(&got, &ngot, VKMTL_C_SIGNAL);
	wb_pass at = wb_pass_open(&got, &ngot, &begun, (uint32_t)sizeof(begun));
	CHECK(at.at == 24 && at.count == 1 && ngot == 2);
	size_t cap = got.cap;
	draws(&got, &ngot, 0, 300);
	CHECK(got.cap > cap);
	uint32_t kind, size;
	memcpy(&kind, got.p + at.at, 4);
	memcpy(&size, got.p + at.at + 4, 4);
	CHECK(kind == VKMTL_C_RENDER_PASS && size == sizeof(vkmtl_pass));
	CHECK(memcmp(got.p + at.at + 8, &begun, sizeof(begun)) == 0);
	wb_pass_patch(&got, at, &ended, (uint32_t)sizeof(ended));
	CHECK(wb_cmd(&got, VKMTL_C_RE_END, NULL, 0, NULL, 0) == 0);
	ngot++;
	other(&got, &ngot, VKMTL_C_WAIT);
	CHECK(ngot == 1 + 1 + 900 + 1 + 1);
	CHECK(same(&got, ngot, &want, nwant));
	free(want.p); free(list.p); free(got.p);
}

// Anything else added before endEncoding (Metal forbids it) takes the pass out to the encoder's own list: the command
// buffer ends as it did when the encoder always had one, the other command first and the whole pass at endEncoding.
static void test_detach_restores_own_list(void) {
	vkmtl_pass begun = pass_with(4), ended = pass_with(1);
	wbuf want = { NULL, 0, 0 }, list = { NULL, 0, 0 }, got = { NULL, 0, 0 }, own = { NULL, 0, 0 };
	uint32_t nwant = 0, nlist = 0, ngot = 0, nown = 0;
	other(&want, &nwant, VKMTL_C_SIGNAL);
	draws(&list, &nlist, 0, 40);
	other(&want, &nwant, VKMTL_C_COPY_BB);
	draws(&list, &nlist, 40, 25);
	end_with_list(&want, &nwant, &ended, &list, nlist);

	other(&got, &ngot, VKMTL_C_SIGNAL);
	wb_pass at = wb_pass_open(&got, &ngot, &begun, (uint32_t)sizeof(begun));
	draws(&got, &ngot, 0, 40);
	wb_pass_detach(&got, &ngot, at, (uint32_t)sizeof(begun), &own, &nown);
	CHECK(got.n == at.at && ngot == at.count && nown == 120);
	other(&got, &ngot, VKMTL_C_COPY_BB);
	draws(&own, &nown, 40, 25);
	end_with_list(&got, &ngot, &ended, &own, nown);
	CHECK(same(&got, ngot, &want, nwant));
	free(want.p); free(list.p); free(got.p); free(own.p);
}

// An encoder released without endEncoding: nothing of its pass stays in the list (as its own list went nowhere).
static void test_drop_leaves_list_as_before(void) {
	vkmtl_pass begun = pass_with(4);
	wbuf got = { NULL, 0, 0 };
	uint32_t ngot = 0;
	other(&got, &ngot, VKMTL_C_SIGNAL);
	char before[24];
	memcpy(before, got.p, sizeof(before));
	wb_pass at = wb_pass_open(&got, &ngot, &begun, (uint32_t)sizeof(begun));
	draws(&got, &ngot, 0, 10);
	wb_pass_detach(&got, &ngot, at, (uint32_t)sizeof(begun), NULL, NULL);
	CHECK(got.n == sizeof(before) && ngot == 1 && memcmp(got.p, before, sizeof(before)) == 0);
	// a pass with no command, dropped at once
	at = wb_pass_open(&got, &ngot, &begun, (uint32_t)sizeof(begun));
	wb_pass_detach(&got, &ngot, at, (uint32_t)sizeof(begun), NULL, NULL);
	CHECK(got.n == sizeof(before) && ngot == 1);
	free(got.p);
}

// The keep ring: binding any of the last 8 objects again adds nothing; a 9th distinct one pushes the oldest out.
static void test_recent_keeps_each_object_once(void) {
	static char objs[10];
	wb_recent r;
	wb_recent_clear(&r);
	int added = 0;
	// a pass binding the same pipeline and buffer and one of two textures, draw after draw
	for (int draw = 0; draw < 100; draw++) {
		const void* binds[4] = { &objs[0], &objs[1], &objs[2 + draw % 2], &objs[1] };
		for (int i = 0; i < 4; i++) added += !wb_recent_note(&r, binds[i]);
	}
	CHECK(added == 4);
	for (int i = 4; i < 10; i++) CHECK(wb_recent_note(&r, &objs[i]) == 0);
	// 10 distinct: objs 0 and 1, the oldest, went
	CHECK(wb_recent_note(&r, &objs[0]) == 0);
	CHECK(wb_recent_note(&r, &objs[9]) == 1);
	CHECK(wb_recent_note(&r, &objs[2]) == 0);
	// completion empties it with _keep: everything is noted afresh
	wb_recent_clear(&r);
	CHECK(wb_recent_note(&r, &objs[9]) == 0);
}

// Reusing a pooled wbuf resets length to 0, keeps capacity, avoids realloc on subsequent passes, and writes
// byte-identical command lists.
static void test_pool_reuse_and_reset(void) {
	wb_pool pool;
	wb_pool_init(&pool);
	wbuf b = wb_pool_take(&pool);
	CHECK(b.p == NULL && b.n == 0 && b.cap == 0);

	// First frame grows the buffer.
	uint32_t count = 0;
	vkmtl_pass p = pass_with(1);
	wb_pass at = wb_pass_open(&b, &count, &p, (uint32_t)sizeof(p));
	draws(&b, &count, 0, 80);
	wb_pass_patch(&b, at, &p, (uint32_t)sizeof(p));
	CHECK(wb_cmd(&b, VKMTL_C_RE_END, NULL, 0, NULL, 0) == 0);
	count++;
	char* orig_p = b.p;
	size_t orig_cap = b.cap;
	CHECK(orig_p != NULL && orig_cap > 0 && orig_cap <= WB_POOL_MAX_CAP);

	// Returning zeroes the caller's wbuf and stores the backing allocation.
	wb_pool_put(&pool, &b);
	CHECK(b.p == NULL && b.n == 0 && b.cap == 0 && pool.count == 1);

	// Next CB reuses the exact allocation with n == 0 and no realloc for a smaller pass.
	wbuf reused = wb_pool_take(&pool);
	CHECK(reused.p == orig_p && reused.n == 0 && reused.cap == orig_cap && pool.count == 0);

	wbuf fresh = { NULL, 0, 0 };
	uint32_t nreused = 0, nfresh = 0;
	draws(&reused, &nreused, 0, 20);
	draws(&fresh, &nfresh, 0, 20);
	CHECK(reused.p == orig_p && reused.cap == orig_cap);
	CHECK(same(&reused, nreused, &fresh, nfresh));

	wb_pool_put(&pool, &reused);
	CHECK(pool.count == 1);
	wb_pool_drain(&pool);
	CHECK(pool.count == 0);
	// Draining an empty pool is a safe no-op.
	wb_pool_drain(&pool);
	CHECK(pool.count == 0);
	free(fresh.p);
}

// Capacity cap (WB_POOL_MAX_CAP) and slot bound (WB_POOL_MAX): oversized and overflow buffers are freed instead of
// retained (verified leak-free under ASan).
static void test_pool_cap_limit_and_bound(void) {
	wb_pool pool;
	wb_pool_init(&pool);

	// Putting an empty buffer is a no-op.
	wbuf empty = { NULL, 0, 0 };
	wb_pool_put(&pool, &empty);
	CHECK(pool.count == 0);

	// Oversized buffer (> WB_POOL_MAX_CAP) is freed immediately, not pooled.
	wbuf over = { (char*)malloc(WB_POOL_MAX_CAP + 1), 64, WB_POOL_MAX_CAP + 1 };
	CHECK(over.p != NULL);
	wb_pool_put(&pool, &over);
	CHECK(over.p == NULL && over.n == 0 && over.cap == 0 && pool.count == 0);

	// Exact WB_POOL_MAX_CAP buffer IS retained.
	wbuf exact = { (char*)malloc(WB_POOL_MAX_CAP), 64, WB_POOL_MAX_CAP };
	CHECK(exact.p != NULL);
	char* exact_p = exact.p;
	wb_pool_put(&pool, &exact);
	CHECK(exact.p == NULL && pool.count == 1);
	wbuf got = wb_pool_take(&pool);
	CHECK(got.p == exact_p && got.n == 0 && got.cap == WB_POOL_MAX_CAP && pool.count == 0);
	free(got.p);

	// Filling past WB_POOL_MAX keeps the first WB_POOL_MAX in LIFO order and frees the overflow.
	char* kept[WB_POOL_MAX];
	for (uint32_t i = 0; i < WB_POOL_MAX + 4; i++) {
		size_t cap = 128u * (i + 1u);
		wbuf item = { (char*)malloc(cap), 32, cap };
		CHECK(item.p != NULL);
		if (i < WB_POOL_MAX) kept[i] = item.p;
		wb_pool_put(&pool, &item);
		CHECK(item.p == NULL && item.n == 0 && item.cap == 0);
	}
	CHECK(pool.count == WB_POOL_MAX);
	for (uint32_t i = WB_POOL_MAX; i > 0; i--) {
		wbuf item = wb_pool_take(&pool);
		CHECK(item.p == kept[i - 1] && item.n == 0 && item.cap == 128u * i);
		free(item.p);
	}
	CHECK(pool.count == 0);
	wbuf none = wb_pool_take(&pool);
	CHECK(none.p == NULL && none.n == 0 && none.cap == 0);
}

int main(void) {
	test_in_place_matches_own_list();
	test_detach_restores_own_list();
	test_drop_leaves_list_as_before();
	test_recent_keeps_each_object_once();
	test_pool_reuse_and_reset();
	test_pool_cap_limit_and_bound();
	if (failures) {
		fprintf(stderr, "vkmtl_cmd_test: %d failure(s)\n", failures);
		return 1;
	}
	printf("vkmtl_cmd_test: ok\n");
	return 0;
}
