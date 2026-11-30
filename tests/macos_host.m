#import "../src/macos/host.m"
#import <assert.h>

static bool acceptInput = true;
static int lastKind, first, second, sends;
bool tks_host_input(const void *context,int kind,int a,int b){
    assert(context);
    lastKind=kind;first=a;second=b;sends++;
    return acceptInput;
}

static void check(TKSHost *host,CGEventRef event,CGEventType type,BOOL routed,int kind,int a,int b){
    int before=sends;
    CGEventRef local=capture(NULL,type,event,(__bridge void *)host);
    assert(routed ? local==NULL : local==event);
    assert(sends==before+(routed?1:0));
    if(routed){if(first!=a || second!=b)fprintf(stderr,"type %d actual %d %d expected %d %d\n",type,first,second,a,b);assert(lastKind==kind);assert(first==a);assert(second==b);}
}

// Run explicitly on an unlocked Mac with input access. No events are injected.
static void checkRepeatedCapture(TKSHost *host) {
    host->active = -1;
    for (unsigned mode = 1; mode <= 3; mode++) {
        host->devices[0].mode = mode;
        for (int cycle = 0; cycle < 4; cycle++) {
            [host toggle:0];
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.25, false);
            assert(host->active == 0);
            CGEventRef returnKey = CGEventCreateKeyboardEvent(NULL, kVK_F12, true);
            capture(NULL, kCGEventKeyDown, returnKey, (__bridge void *)host);
            CFRelease(returnKey);
            assert(host->active == -1);
        }
    }
    puts("Repeated Mac capture and return passed in all three modes.");
}

int main(int argc, char **argv){
    @autoreleasepool{
        TKSHost *host=[TKSHost new]; host->devices=[NSMutableArray arrayWithObject:[TKSDevice new]]; host->devices[0].queue=(__bridge void *)host;
        CGEventRef key=CGEventCreateKeyboardEvent(NULL,kVK_ANSI_A,true);
        CGEventRef pointer=CGEventCreateMouseEvent(NULL,kCGEventMouseMoved,CGPointMake(10,10),kCGMouseButtonLeft);
        CGEventSetIntegerValueField(pointer,kCGMouseEventDeltaX,7);
        CGEventSetIntegerValueField(pointer,kCGMouseEventDeltaY,-4);
        for(int mode=1;mode<=3;mode++){
            host->devices[0].mode=mode; host->active=0;
            check(host,key,kCGEventKeyDown,mode&1,1,kVK_ANSI_A,1);
            check(host,key,kCGEventKeyUp,mode&1,1,kVK_ANSI_A,0);
            check(host,pointer,kCGEventMouseMoved,(mode&2)!=0,2,7,-4);
            check(host,pointer,kCGEventLeftMouseDown,(mode&2)!=0,3,0,1);
            check(host,pointer,kCGEventLeftMouseUp,(mode&2)!=0,3,0,0);
            CGEventRef f12=CGEventCreateKeyboardEvent(NULL,kVK_F12,true);
            check(host,f12,kCGEventKeyDown,true,0,0,0);
            assert(host->active==-1);
            check(host,key,kCGEventKeyDown,false,0,0,0);
            check(host,pointer,kCGEventMouseMoved,false,0,0,0);
            CFRelease(f12);
        }
        for (unsigned mode = 1; mode <= 3; mode++) {
            host->active = 0;
            host->devices[0].mode = mode;
            for (int accepted = 0; accepted <= 1; accepted++) {
                acceptInput = accepted;
                check(host,pointer,kCGEventMouseMoved,(mode & 2)!=0,2,7,-4);
                check(host,pointer,kCGEventLeftMouseDown,(mode & 2)!=0,3,0,1);
                check(host,pointer,kCGEventLeftMouseUp,(mode & 2)!=0,3,0,0);
                CGEventSetIntegerValueField(pointer,kCGMouseEventButtonNumber,4);
                assert(capture(NULL,kCGEventOtherMouseDown,pointer,(__bridge void *)host)
                       == ((mode & 2) ? NULL : pointer));
                CGEventSetIntegerValueField(pointer,kCGMouseEventButtonNumber,0);
                for (CGKeyCode code = 0; code < 128; code++) {
                    if (code == kVK_F12) continue;
                    CGEventSetIntegerValueField(key, kCGKeyboardEventKeycode, code);
                    CGEventSetFlags(key, 0);
                    check(host,key,kCGEventKeyDown,mode & 1,1,code,1);
                    check(host,key,kCGEventKeyUp,mode & 1,1,code,0);
                }
            }
        }
        host->active = 0;
        host->devices[0].mode = 3;
        host->lastSourcePID = 42;
        host->lastSourceIsRemote = YES;
        CGEventSetIntegerValueField(key,kCGEventSourceUnixProcessID,42);
        CGEventSetIntegerValueField(pointer,kCGEventSourceUnixProcessID,42);
        check(host,key,kCGEventKeyDown,false,0,0,0);
        check(host,pointer,kCGEventMouseMoved,false,0,0,0);
        if (argc == 2 && strcmp(argv[1], "--live-tap") == 0) checkRepeatedCapture(host);
        host->active = 0;
        [host advertise];
        assert(host->action == 1 && host->active == 0);
        CFRelease(key);CFRelease(pointer);
        puts("Keyboard only, mouse only, both, local pass-through, and F12 release passed.");
    }
}
