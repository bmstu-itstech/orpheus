// Standalone AppKit window. Its entire runtime ships with macOS, so it can
// report progress even on the first launch, before Qt exists on disk.
#import <Cocoa/Cocoa.h>
#import <CoreGraphics/CoreGraphics.h>
#include <fcntl.h>
#include <unistd.h>

static BOOL hasWindow(pid_t pid) {
    NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
    for (NSDictionary *info in windows) {
        if ([info[(id)kCGWindowOwnerPID] intValue] == pid &&
            [info[(id)kCGWindowLayer] intValue] == 0) return YES;
    }
    return NO;
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSWindow *win = [[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,490,112)
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
        win.title = @"Запуск Orpheus";
        NSTextField *label = [NSTextField labelWithString:@"Подготавливаем запуск…"];
        label.frame = NSMakeRect(24,66,442,22);
        NSProgressIndicator *bar = [[NSProgressIndicator alloc] initWithFrame:NSMakeRect(24,31,379,16)];
        bar.indeterminate = NO; bar.maxValue = 100;
        NSTextField *percent = [NSTextField labelWithString:@"0 %"];
        percent.frame = NSMakeRect(408,30,58,18); percent.alignment = NSTextAlignmentRight;
        for (NSView *v in @[label,bar,percent]) [win.contentView addSubview:v];
        [win center]; [win orderFrontRegardless];
        fcntl(STDIN_FILENO,F_SETFL,O_NONBLOCK);
        NSMutableData *input = [NSMutableData data];
        __block pid_t target = 0;
        [NSTimer scheduledTimerWithTimeInterval:0.08 repeats:YES block:^(NSTimer *timer) {
            char buf[4096]; ssize_t n;
            while ((n=read(STDIN_FILENO,buf,sizeof(buf)))>0) [input appendBytes:buf length:n];
            if (n==0) { [NSApp terminate:nil]; return; }
            while (input.length) {
                const char *b=input.bytes, *e=memchr(b,'\n',input.length);
                if (!e) break;
                NSUInteger len=e-b;
                NSString *line=[[NSString alloc] initWithBytes:b length:len encoding:NSUTF8StringEncoding];
                [input replaceBytesInRange:NSMakeRange(0,len+1) withBytes:NULL length:0];
                NSArray *fields=[line componentsSeparatedByString:@"\t"];
                if (fields.count!=2) continue;
                if ([fields[0] isEqual:@"pid"]) {target=[fields[1] intValue];continue;}
                bar.doubleValue=[fields[0] doubleValue]; label.stringValue=fields[1];
                percent.stringValue=[fields[0] stringByAppendingString:@" %"];
            }
            if (target && hasWindow(target)) {
                bar.doubleValue=100;percent.stringValue=@"100 %";label.stringValue=@"Окно Orpheus открыто";
                [win displayIfNeeded];[timer invalidate];
                dispatch_after(dispatch_time(DISPATCH_TIME_NOW,120*NSEC_PER_MSEC),dispatch_get_main_queue(),^{[NSApp terminate:nil];});
            }
        }];
        [NSApp run];
    }
    return 0;
}
