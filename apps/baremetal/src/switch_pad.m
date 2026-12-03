// Raw HID reports of Switch Pro-style pads. GameController lists a Switch pad only when it
// reports a vendor and product id; a licensed one often reports 0 and 0 and is never listed.
// The reports are read on the main thread's run loop, which the window's event loop turns.
#import <Foundation/Foundation.h>
#import <IOKit/hid/IOHIDLib.h>
#import <string.h>
#import <time.h>

enum { FULL_REPORT_ID = 0x30, MAX_REPORT = 64, STALE_NS = 500000000 };

static IOHIDManagerRef manager;
static uint8_t latest[MAX_REPORT];
static size_t latest_size;
static uint64_t latest_at;

static void on_report(void *context, IOReturn result, void *sender, IOHIDReportType type,
                      uint32_t report_id, uint8_t *report, CFIndex length) {
    // The report id is the first byte. Other pads send other ids and are GameController's.
    if (report_id != FULL_REPORT_ID || length < 12 || length > MAX_REPORT) return;
    memcpy(latest, report, (size_t)length);
    latest_size = (size_t)length;
    latest_at = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
}

// Copies the last full input report into `out` and returns its size; 0 when no Switch-style
// pad has reported in the last half second (none connected, asleep or gone).
size_t bm_switch_pad_report(uint8_t *out, size_t capacity) {
    if (!manager) {
        manager = IOHIDManagerCreate(kCFAllocatorDefault, kIOHIDOptionsTypeNone);
        NSDictionary *gamepad = @{@kIOHIDDeviceUsagePageKey: @(kHIDPage_GenericDesktop),
                                  @kIOHIDDeviceUsageKey: @(kHIDUsage_GD_GamePad)};
        IOHIDManagerSetDeviceMatching(manager, (__bridge CFDictionaryRef)gamepad);
        IOHIDManagerRegisterInputReportCallback(manager, on_report, NULL);
        IOHIDManagerScheduleWithRunLoop(manager, CFRunLoopGetMain(), kCFRunLoopDefaultMode);
        IOReturn opened = IOHIDManagerOpen(manager, kIOHIDOptionsTypeNone);
        if (opened != kIOReturnSuccess) NSLog(@"controller: HID gamepads cannot be read (%#x)", opened);
    }
    if (!latest_size || latest_size > capacity
        || clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - latest_at > STALE_NS) {
        return 0;
    }
    memcpy(out, latest, latest_size);
    return latest_size;
}
