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

int main(void) {
	test_in_place_matches_own_list();
	test_detach_restores_own_list();
	test_drop_leaves_list_as_before();
	test_recent_keeps_each_object_once();
	if (failures) {
		fprintf(stderr, "vkmtl_cmd_test: %d failure(s)\n", failures);
		return 1;
	}
	printf("vkmtl_cmd_test: ok\n");
	return 0;
}
