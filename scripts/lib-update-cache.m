// Scratch Sparkle tool seam: Foundation's cache lookup ignores HOME on macOS.
// Injected ONLY into ad-hoc-signed scratch copies; the write sandbox is the
// independent safety barrier if an OS/tool change bypasses this method.
#import <Foundation/Foundation.h>
#import <objc/runtime.h>
#include <stdlib.h>

static NSArray<NSURL *> *(*originalURLs)(id, SEL, NSSearchPathDirectory, NSSearchPathDomainMask);
static NSArray<NSURL *> *scratchURLs(id object, SEL selector, NSSearchPathDirectory directory, NSSearchPathDomainMask domains) {
    if (directory == NSCachesDirectory && domains == NSUserDomainMask) {
        NSString *home = [NSString stringWithUTF8String:getenv("HOME")];
        return @[[NSURL fileURLWithPath:[home stringByAppendingPathComponent:@"Library/Caches"] isDirectory:YES]];
    }
    return originalURLs(object, selector, directory, domains);
}
__attribute__((constructor)) static void redirectCache(void) {
    unsetenv("DYLD_INSERT_LIBRARIES");
    @autoreleasepool {
        const char *raw = getenv("HOME");
        if (!raw || raw[0] != '/') abort();
        NSString *home = [NSString stringWithUTF8String:raw];
        if (![[NSFileManager defaultManager] fileExistsAtPath:[home stringByAppendingPathComponent:@".update-tools-home"]]) abort();
        Method method = class_getInstanceMethod([NSFileManager class], @selector(URLsForDirectory:inDomains:));
        if (!method) abort();
        originalURLs = (void *)method_setImplementation(method, (IMP)scratchURLs);
    }
}
