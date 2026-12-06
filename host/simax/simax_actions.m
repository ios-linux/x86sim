// x86Sim: simax's action requests for agents (agent tools round 2; host side tools/launcher/core/src/axact.rs, protocol
// docs/protocols/SIMAX.md). Kept apart from simax.m, which calls simax_actions_handle() from its request dispatch.
//
//   focus                  the first responder: oid, class, kind (textfield / securefield / searchfield / textview / web /
//                          keyinput / other), its frame on the screen, value, placeholder, and the oids of the views it
//                          is inside (the host matches a tapped element against them)
//   control, setvalue      controls: simax_controls.m
#include <TargetConditionals.h>
#if TARGET_OS_WATCH
#include <AvailabilityInternal.h>
#undef __API_UNAVAILABLE_PLATFORM_watchos
#define __API_UNAVAILABLE_PLATFORM_watchos watchos,introduced=2.0
#endif
#import <UIKit/UIKit.h>
#import <objc/runtime.h>
#import <objc/message.h>
#include <unistd.h>

// from simax.m
id simax_find_oid(NSString* oid);
UIResponder* simax_first_responder(void);
NSString* simax_hex(id o);
NSString* simax_input_binding(UIResponder* r, NSString* oid, int* verifiedPrivacy, const char** missOut);
int simax_input_privacy(id e, uint64_t t);

static BOOL isa_(id o, NSString* cls) {
	Class c = NSClassFromString(cls);
	return c && [o isKindOfClass:c];
}

static NSString* s_(id v) {
	if (!v) return nil;
	if ([v isKindOfClass:[NSString class]]) return [(NSString*)v length] ? v : nil;
	if ([v isKindOfClass:[NSAttributedString class]]) { NSString* s = [v string]; return s.length ? s : nil; }
	if ([v respondsToSelector:@selector(stringValue)]) return [v stringValue];
	return nil;
}

static id kv(id o, NSString* k) {
	@try { return [o valueForKey:k]; } @catch (id ex) { return nil; }
}

static NSArray* rect_a(CGRect f) {
	return @[ @(round(f.origin.x * 10) / 10), @(round(f.origin.y * 10) / 10), @(round(f.size.width * 10) / 10), @(round(f.size.height * 10) / 10) ];
}

// ---------------------------------------------------------------------------------------------------------------------
// focus
static NSDictionary* focus_info(NSString* expected) {
	UIResponder* r = simax_first_responder();
	if (!r) return @{ @"focused": @NO };
	NSMutableDictionary* d = [NSMutableDictionary dictionary];
	NSString* cls = NSStringFromClass([r class]);
	d[@"focused"] = @YES;
	d[@"pid"] = @(getpid());
	d[@"oid"] = simax_hex(r);
	d[@"class"] = cls;
	BOOL input = [r conformsToProtocol:@protocol(UIKeyInput)];
	d[@"text_input"] = @(input);
	NSString* kind = @"other";
	uint64_t rt = 0;
	@try { rt = [r accessibilityTraits]; } @catch (id ex) { rt = 0; }
	int privacy = simax_input_privacy(r, rt);
	const char* bindMiss = NULL;
	NSString* binding = expected ? simax_input_binding(r, expected, &privacy, &bindMiss) : nil;
	if (binding) {
		input = YES;
		d[@"text_input"] = @YES;
		d[@"input_binding"] = binding;
		d[@"expected_oid"] = expected;
	} else if (bindMiss) {
		d[@"binding_miss"] = @(bindMiss);
	}
	BOOL secure = (privacy == 1);
	if ([cls containsString:@"WKContentView"]) {
		kind = @"web";
		if (privacy == 0) privacy = 2;  // DOM password state is owned by JS, not UIKit
	}
	else if (secure) kind = @"securefield";
	else if (isa_(r, @"UISearchTextField")) kind = @"searchfield";
	else if (isa_(r, @"UITextField")) kind = @"textfield";
	else if (isa_(r, @"UITextView")) kind = @"textview";
	else if (input) kind = @"keyinput";
	d[@"kind"] = kind;
	d[@"privacy"] = privacy == 1 ? @"secure" : (privacy == 2 ? @"unknown" : @"plain");
	if ([r isKindOfClass:[UIView class]]) {
		UIView* v = (UIView*)r;
		if (v.window) d[@"frame"] = rect_a(UIAccessibilityConvertFrameToScreenCoordinates(v.bounds, v));
		NSMutableArray* up = [NSMutableArray array];
		for (UIView* p = v.superview; p && up.count < 40; p = p.superview) [up addObject:simax_hex(p)];
		d[@"inside"] = up;
	}
	if (![kind isEqualToString:@"web"] && ![kind isEqualToString:@"other"]) {
		if (privacy == 0) {
			NSString* t = s_(kv(r, @"text"));
			if (t) d[@"value"] = t;
		}
		NSString* ph = [r respondsToSelector:@selector(placeholder)] ? s_(((id(*)(id, SEL))objc_msgSend)(r, @selector(placeholder))) : nil;
		if (ph) d[@"placeholder"] = ph;
		NSString* l = s_([r accessibilityLabel]);
		if (l) d[@"label"] = l;
		NSString* i = s_(kv(r, @"accessibilityIdentifier"));
		if (i) d[@"id"] = i;
	}
	return d;
}

BOOL simax_controls_handle(NSString* op, NSDictionary* req, void (^reply)(NSDictionary*));

BOOL simax_actions_handle(NSString* op, NSDictionary* req, void (^reply)(NSDictionary*)) {
	if ([op isEqualToString:@"focus"]) { reply(focus_info(req[@"expected_oid"])); return YES; }
	return simax_controls_handle(op, req, reply);   // control, setvalue (simax_controls.m)
}
