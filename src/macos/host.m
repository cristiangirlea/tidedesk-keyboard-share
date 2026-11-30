#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <libproc.h>
#import <IOKit/hidsystem/IOLLEvent.h>

extern bool tks_host_input(const void *, int, int, int);
@interface TKSDevice : NSObject
@property void *queue;
@property(copy) NSString *name;
@property unsigned mode, grant, digit, number;
@property EventHotKeyRef shortcut;
@end
@implementation TKSDevice
@end
static const OSType hotKeySignature = 'TKS5';
static const UInt32 digitKey[] = {
    0,          kVK_ANSI_1, kVK_ANSI_2, kVK_ANSI_3, kVK_ANSI_4,
    kVK_ANSI_5, kVK_ANSI_6, kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9};
static NSString *const profilesKey = @"HostComputerProfiles";

@interface TKSHost : NSObject {
@public
  NSMutableArray<TKSDevice *> *devices;
  EventHandlerRef handler;
  CFMachPortRef tap;
  CFRunLoopSourceRef source;
  CGPoint localCursor;
  pid_t lastSourcePID;
  BOOL lastSourceIsRemote;
  BOOL mouseDetached;
  NSInteger active;
  NSInteger action;
}
@property NSWindow *window;
@property NSStatusItem *panel;
@property NSTextField *status;
@property NSPopUpButton *computers, *shortcut;
@property NSButton *keyboard, *mouse, *save, *forget, *route, *disconnect;
- (void)local;
- (void)toggle:(NSInteger)slot;
- (void)reload;
- (void)selectPeer;
- (BOOL)bind:(NSUInteger)digit slot:(NSInteger)slot;
@end
static TKSHost *controller;

static OSStatus shortcutPressed(EventHandlerCallRef next, EventRef event,
                                void *context) {
  (void)next;
  (void)context;
  EventHotKeyID key;
  if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL,
                        sizeof(key), NULL, &key) != noErr ||
      key.signature != hotKeySignature || key.id >= controller->devices.count)
    return eventNotHandledErr;
  [controller toggle:key.id];
  return noErr;
}
static bool modifierDown(CGKeyCode key, CGEventFlags flags) {
  switch (key) {
  case kVK_Shift:
    return flags & NX_DEVICELSHIFTKEYMASK;
  case kVK_RightShift:
    return flags & NX_DEVICERSHIFTKEYMASK;
  case kVK_Control:
    return flags & NX_DEVICELCTLKEYMASK;
  case kVK_RightControl:
    return flags & NX_DEVICERCTLKEYMASK;
  case kVK_Option:
    return flags & NX_DEVICELALTKEYMASK;
  case kVK_RightOption:
    return flags & NX_DEVICERALTKEYMASK;
  case kVK_Command:
    return flags & NX_DEVICELCMDKEYMASK;
  case kVK_RightCommand:
    return flags & NX_DEVICERCMDKEYMASK;
  default:
    return false;
  }
}
static CGEventRef capture(CGEventTapProxy proxy, CGEventType type,
                          CGEventRef event, void *context) {
  (void)proxy;
  TKSHost *host = (__bridge TKSHost *)context;
  if (type == kCGEventTapDisabledByTimeout ||
      type == kCGEventTapDisabledByUserInput) {
    [host local];
    return event;
  }
  NSInteger slot = host->active;
  if (slot < 0)
    return event;
  // Remote Access injects into the same Quartz stream as the physical devices.
  pid_t pid = (pid_t)CGEventGetIntegerValueField(event, kCGEventSourceUnixProcessID);
  if (pid > 0 && pid != host->lastSourcePID) {
    char path[PROC_PIDPATHINFO_MAXSIZE];
    host->lastSourceIsRemote = proc_pidpath(pid, path, sizeof(path)) > 0 &&
        [[NSString stringWithUTF8String:path] hasSuffix:@"/Contents/MacOS/tidedesk-macos-host"];
    host->lastSourcePID = pid;
  }
  if (pid > 0 && host->lastSourceIsRemote) {
    if (host->mouseDetached &&
        (type == kCGEventMouseMoved || type == kCGEventLeftMouseDragged ||
         type == kCGEventRightMouseDragged || type == kCGEventOtherMouseDragged))
      host->localCursor = CGEventGetLocation(event);
    return event;
  }
  if (type == (CGEventType)NSEventTypeSystemDefined) {
    // Auxiliary keyboard buttons (including media keys) use system events.
    if ((host->devices[slot].mode & 1) && [NSEvent eventWithCGEvent:event].subtype == NX_SUBTYPE_AUX_CONTROL_BUTTONS)
      return NULL;
    return event;
  }
  int kind = 0, a = 0, b = 0;
  if (type == kCGEventKeyDown || type == kCGEventKeyUp ||
      type == kCGEventFlagsChanged) {
    CGKeyCode key =
        (CGKeyCode)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
    if (key == kVK_F12) {
      if (type == kCGEventKeyDown)
        [host local];
      return NULL;
    }
    CGEventFlags flags = CGEventGetFlags(event);
    CGEventFlags chord = kCGEventFlagMaskControl | kCGEventFlagMaskAlternate;
    CGEventFlags modifiers = chord | kCGEventFlagMaskCommand | kCGEventFlagMaskShift;
    if (type == kCGEventKeyDown && (flags & modifiers) == chord) {
      for (NSUInteger i = 0; i < host->devices.count; i++)
        if (host->devices[i].queue && host->devices[i].digit &&
            digitKey[host->devices[i].digit] == key) {
          if (!CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat))
            [host toggle:i];
          return NULL;
        }
    }
    if (!(host->devices[slot].mode & 1))
      return event;
    b = type == kCGEventFlagsChanged ? modifierDown(key, flags)
                                     : type == kCGEventKeyDown;
    if (type == kCGEventFlagsChanged && key == kVK_CapsLock) {
      tks_host_input(host->devices[slot].queue, 1, key, 1);
      b = 0;
    }
    // A missing mapping or rejected enqueue must not execute the key locally.
    tks_host_input(host->devices[slot].queue, 1, key, b);
    return NULL;
  } else {
    if (!(host->devices[slot].mode & 2))
      return event;
    switch (type) {
    case kCGEventMouseMoved:
    case kCGEventLeftMouseDragged:
    case kCGEventRightMouseDragged:
    case kCGEventOtherMouseDragged:
      if (host->mouseDetached &&
          !CGPointEqualToPoint(CGEventGetLocation(event), host->localCursor))
        CGWarpMouseCursorPosition(host->localCursor);
      kind = 2;
      a = (int)CGEventGetIntegerValueField(event, kCGMouseEventDeltaX);
      b = (int)CGEventGetIntegerValueField(event, kCGMouseEventDeltaY);
      break;
    case kCGEventLeftMouseDown:
    case kCGEventLeftMouseUp:
    case kCGEventRightMouseDown:
    case kCGEventRightMouseUp:
    case kCGEventOtherMouseDown:
    case kCGEventOtherMouseUp:
      kind = 3;
      a = (int)CGEventGetIntegerValueField(event, kCGMouseEventButtonNumber);
      if (a > 2)
        return NULL;
      b = (type == kCGEventLeftMouseDown || type == kCGEventRightMouseDown ||
           type == kCGEventOtherMouseDown);
      break;
    case kCGEventScrollWheel:
      kind = 4;
      a = (int)CGEventGetIntegerValueField(event,
                                           kCGScrollWheelEventDeltaAxis1) *
          120;
      break;
    default:
      return event;
    }
  }
  tks_host_input(host->devices[slot].queue, kind, a, b);
  return NULL;
}
@implementation TKSHost
- (void)openPanel:(id)sender {
  [NSApp activateIgnoringOtherApps:YES];
  [self.window makeKeyAndOrderFront:sender];
}
- (NSDictionary *)profiles {
  return [[NSUserDefaults standardUserDefaults] dictionaryForKey:profilesKey]
             ?: @{};
}
- (NSString *)profileKey:(NSString *)name number:(NSUInteger)number in:(NSDictionary *)all {
  if (number) for (NSString *key in all)
    if ([all[key][@"number"] unsignedIntegerValue] == number) return key;
  return name;
}
- (NSUInteger)shortcutFor:(TKSDevice *)device in:(NSDictionary *)all {
  NSDictionary *saved=all[[self profileKey:device.name number:device.number in:all]];
  if (saved) return [saved[@"shortcut"] unsignedIntegerValue];
  if (device.number>9) return 0;
  for (NSDictionary *p in all.allValues)
    if ([p[@"shortcut"] unsignedIntegerValue]==device.number) return 0;
  return device.number;
}
- (void)applyShortcuts:(NSDictionary *)all {
  for (NSUInteger i=0;i<devices.count;i++) if(devices[i].queue &&
      devices[i].digit!=[self shortcutFor:devices[i] in:all]) [self bind:0 slot:i];
  for (NSUInteger i=0;i<devices.count;i++) if(devices[i].queue)
    [self bind:[self shortcutFor:devices[i] in:all] slot:i];
}
- (NSInteger)selected {
  NSString *name = self.computers.titleOfSelectedItem;
  for (NSUInteger i = 0; i < controller->devices.count; i++)
    if ([devices[i].name isEqual:name])
      return i;
  return -1;
}
- (void)local {
  if (active >= 0) {
    tks_host_input(devices[active].queue, 0, 0, 0);
    active = -1;
    self.panel.button.title = @"";
  }
  // Detach the old source before the next route can receive its disable event.
  if (source) {
    CFRunLoopRemoveSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
    CFRelease(source);
    source = NULL;
  }
  if (tap) {
    CFMachPortInvalidate(tap);
    CFRelease(tap);
    tap = NULL;
  }
  if (mouseDetached) {
    CGAssociateMouseAndMouseCursorPosition(true);
    mouseDetached = NO;
  }
  self.status.stringValue = @"Input is local on this Mac.";
}
- (void)toggle:(NSInteger)i {
  BOOL returning = active == i;
  [self local];
  if (returning || i < 0 || (NSUInteger)i>=devices.count || !devices[i].queue || !devices[i].mode)
    return;
  if (!tap) {
    CGEventMask mask = 0;
    const CGEventType events[] = {
        kCGEventKeyDown,           kCGEventKeyUp,
        kCGEventFlagsChanged,      kCGEventMouseMoved,
        kCGEventLeftMouseDragged,  kCGEventRightMouseDragged,
        kCGEventOtherMouseDragged, kCGEventLeftMouseDown,
        kCGEventLeftMouseUp,       kCGEventRightMouseDown,
        kCGEventRightMouseUp,      kCGEventOtherMouseDown,
        kCGEventOtherMouseUp,      kCGEventScrollWheel,
        (CGEventType)NSEventTypeSystemDefined};
    for (unsigned j = 0; j < sizeof(events) / sizeof(*events); j++)
      mask |= CGEventMaskBit(events[j]);
    // Intercept physical mouse movement before the session updates its cursor.
    CGEventTapLocation location = (devices[i].mode & 2) ? kCGHIDEventTap : kCGSessionEventTap;
    tap = CGEventTapCreate(location, kCGHeadInsertEventTap,
                           kCGEventTapOptionDefault, mask, capture,
                           (__bridge void *)self);
    if (!tap) {
      self.status.stringValue = AXIsProcessTrusted()
          ? @"macOS allowed control, but input capture could not start. Return to your unlocked desktop and retry."
          : @"Enable this copy of TideDesk Keyboard Share in Privacy & Security → Device Control and Data Access (Accessibility on older Macs).";
      return;
    }
    source = CFMachPortCreateRunLoopSource(NULL, tap, 0);
    CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
  }
  if (devices[i].mode & 2) {
    CGEventRef current = CGEventCreate(NULL);
    if (!current) {
      [self local];
      return;
    }
    localCursor = CGEventGetLocation(current);
    CFRelease(current);
    if (CGAssociateMouseAndMouseCursorPosition(false) != kCGErrorSuccess) {
      [self local];
      self.status.stringValue = @"Mouse sharing could not start. The mouse is local.";
      return;
    }
    mouseDetached = YES;
  }
  [self.window makeFirstResponder:nil];
  active = i;
  self.panel.button.title = [NSString stringWithFormat:@"%u",devices[i].number];
  tks_host_input(devices[i].queue, 5, 0, 0);
  CGEventTapEnable(tap, true);
  NSArray *labels = @[ @"", @"keyboard", @"mouse", @"keyboard and mouse" ];
  self.status.stringValue =
      [NSString stringWithFormat:@"Sharing %@ with %@. F12 returns here.",
                                 labels[devices[i].mode], devices[i].name];
}
- (BOOL)bind:(NSUInteger)d slot:(NSInteger)i {
  if (d==0){if(devices[i].shortcut)UnregisterEventHotKey(devices[i].shortcut);devices[i].shortcut=NULL;devices[i].digit=0;return YES;}
  if (d > 9)
    return NO;
  if (devices[i].shortcut && devices[i].digit == d)
    return YES;
  EventHotKeyID key = {hotKeySignature, (UInt32)i};
  EventHotKeyRef replacement = NULL;
  if (RegisterEventHotKey(digitKey[d], controlKey | optionKey, key,
                          GetApplicationEventTarget(), 0,
                          &replacement) != noErr)
    return NO;
  if (devices[i].shortcut)
    UnregisterEventHotKey(devices[i].shortcut);
  devices[i].shortcut = replacement;
  devices[i].digit = (unsigned)d;
  return YES;
}
- (void)menuSwitch:(NSMenuItem *)item {[self toggle:item.tag];}
- (void)reload {
  NSMenu *menu=[NSMenu new];
  [menu addItemWithTitle:@"Open Keyboard Share" action:@selector(openPanel:) keyEquivalent:@""].target=self;
  for (NSUInteger i=0;i<devices.count;i++) {
    if (!devices[i].queue) continue;
    NSMenuItem *item=[menu addItemWithTitle:[NSString stringWithFormat:@"Guest %u · %@",devices[i].number,devices[i].name] action:@selector(menuSwitch:) keyEquivalent:@""];
    item.target=self;item.tag=i;
  }
  self.panel.menu=menu;
  NSString *old = self.computers.titleOfSelectedItem;
  NSMutableOrderedSet *all = [NSMutableOrderedSet orderedSet];
  for (NSUInteger i = 0; i < controller->devices.count; i++)
    if (devices[i].name)
      [all addObject:devices[i].name];
  [all addObjectsFromArray:[self.profiles.allKeys
                               sortedArrayUsingSelector:@selector(compare:)]];
  [self.computers removeAllItems];
  [self.computers addItemsWithTitles:all.array];
  if (old && [all containsObject:old])
    [self.computers selectItemWithTitle:old];
  [self selectPeer];
}
- (void)selectPeer {
  NSInteger i = self.selected;
  NSString *name = self.computers.titleOfSelectedItem;
  NSDictionary *p = name ? self.profiles[[self profileKey:name number:i>=0?devices[i].number:0 in:self.profiles]] : nil;
  unsigned m = i >= 0 ? devices[i].mode : [p[@"mode"] unsignedIntValue];
  unsigned d = i >= 0 ? devices[i].digit : [p[@"shortcut"] unsignedIntValue];
  [self.shortcut selectItemAtIndex:(d >= 1 && d <= 9) ? d - 1 : 9];
  self.keyboard.state =
      (m & 1) ? NSControlStateValueOn : NSControlStateValueOff;
  self.mouse.state = (m & 2) ? NSControlStateValueOn : NSControlStateValueOff;
  self.keyboard.enabled = name && (i < 0 || (devices[i].grant & 1));
  self.mouse.enabled = name && (i < 0 || (devices[i].grant & 2));
  self.save.enabled = self.shortcut.enabled = name != nil;
  self.forget.enabled = p != nil;
  self.route.enabled = self.disconnect.enabled = i >= 0;
}
- (void)saveProfile {
  NSInteger i = self.selected;
  NSString *name = self.computers.titleOfSelectedItem;
  if (!name)
    return;
  unsigned m = (self.keyboard.state == NSControlStateValueOn ? 1 : 0) |
               (self.mouse.state == NSControlStateValueOn ? 2 : 0);
  NSUInteger d = (self.shortcut.indexOfSelectedItem + 1)%10;
  if (i>=0 && (m & ~devices[i].grant)) {self.status.stringValue=@"Devices not approved.";return;}
  NSDictionary *previous=self.profiles;
  NSString *key=[self profileKey:name number:i>=0?devices[i].number:0 in:previous];
  NSUInteger number=i>=0?devices[i].number:[previous[key][@"number"] unsignedIntegerValue];
  NSMutableDictionary *all=[previous mutableCopy];
  [all removeObjectForKey:key];
  for (NSString *other in all.allKeys) if(d && [all[other][@"shortcut"] unsignedIntegerValue]==d){
    NSMutableDictionary *entry=[all[other] mutableCopy];entry[@"shortcut"]=@0;all[other]=entry;
  }
  all[name]=@{@"mode":@(m),@"shortcut":@(d),@"number":@(number)};
  [self applyShortcuts:all];
  if(i>=0 && devices[i].digit!=d){
    [self applyShortcuts:previous];self.status.stringValue=@"Shortcut unavailable on this Mac.";return;
  }
  if(i>=0){[self local];devices[i].mode=m;}
  [[NSUserDefaults standardUserDefaults] setObject:all forKey:profilesKey];
  [self reload];
  self.status.stringValue = @"Computer settings saved.";
}
- (void)forgetProfile {
  NSString *name = self.computers.titleOfSelectedItem;
  if (!name)
    return;
  NSMutableDictionary *all = [self.profiles mutableCopy];
  NSInteger i=self.selected;
  [all removeObjectForKey:[self profileKey:name number:i>=0?devices[i].number:0 in:all]];
  [self applyShortcuts:all];
  [[NSUserDefaults standardUserDefaults] setObject:all forKey:profilesKey];
  [self disconnectPeer];
  [self reload];
}
- (void)disconnectPeer {
  NSInteger i = self.selected;
  if (i >= 0) {
    [self local];
    action = 10 + i;
  }
}
- (void)startRoute {
  [self toggle:self.selected];
}
- (void)advertise {
  [self.window makeFirstResponder:nil];
  action = 1;
}
- (void)suspend:(NSNotification *)note {
  [self local];
}
@end

static void place(NSView *v, CGFloat x, CGFloat y, CGFloat width,
                  CGFloat height) {
  v.frame = NSMakeRect(x, y, width, height);
  [controller.window.contentView addSubview:v];
}
static NSButton *button(NSString *title, SEL command, CGFloat x, CGFloat y,
                        CGFloat width) {
  NSButton *b = [NSButton buttonWithTitle:title
                                   target:controller
                                   action:command];
  place(b, x, y, width, 32);
  return b;
}
void tks_host_open(void) {
  controller = [TKSHost new];
  controller->devices=[NSMutableArray new];
  controller->active = -1;
  controller.panel = [[NSStatusBar systemStatusBar] statusItemWithLength:NSVariableStatusItemLength];
  NSStatusBarButton *panelButton = controller.panel.button;
  panelButton.image = [NSImage imageWithSystemSymbolName:@"keyboard" accessibilityDescription:@"TideDesk Keyboard Share"];
  panelButton.toolTip = @"TideDesk Keyboard Share";
  panelButton.imagePosition = NSImageLeading;
  panelButton.target = controller;
  panelButton.action = @selector(openPanel:);
  controller.window = [[NSWindow alloc]
      initWithContentRect:NSMakeRect(0, 0, 540, 340)
                styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
                  backing:NSBackingStoreBuffered
                    defer:NO];
  controller.window.title = @"TideDesk Keyboard Share — This Mac";
  controller.window.releasedWhenClosed = NO;
  controller.status = [NSTextField
      wrappingLabelWithString:
          @"Choose Pair a computer, then search for this Mac from Windows."];
  place(controller.status, 22, 275, 496, 42);
  button(@"Pair a computer", @selector(advertise), 20, 236, 150);
  NSTextField *title = [NSTextField labelWithString:@"Computer settings"];
  title.font = [NSFont boldSystemFontOfSize:16];
  place(title, 22, 195, 260, 25);
  controller.computers = [[NSPopUpButton alloc] initWithFrame:NSZeroRect
                                                    pullsDown:NO];
  controller.computers.target = controller;
  controller.computers.action = @selector(selectPeer);
  place(controller.computers, 20, 157, 320, 30);
  controller.shortcut = [[NSPopUpButton alloc] initWithFrame:NSZeroRect
                                                   pullsDown:NO];
  for (int i = 1; i <= 9; i++)
    [controller.shortcut
        addItemWithTitle:[NSString stringWithFormat:@"Ctrl+Option+%d", i]];
  [controller.shortcut addItemWithTitle:@"None"];
  place(controller.shortcut, 348, 157, 170, 30);
  controller.keyboard = [NSButton checkboxWithTitle:@"Keyboard"
                                             target:nil
                                             action:NULL];
  place(controller.keyboard, 24, 120, 145, 27);
  controller.mouse = [NSButton checkboxWithTitle:@"Mouse"
                                          target:nil
                                          action:NULL];
  place(controller.mouse, 180, 120, 145, 27);
  controller.save =
      button(@"Save settings", @selector(saveProfile), 20, 80, 132);
  controller.forget = button(@"Forget", @selector(forgetProfile), 158, 80, 95);
  controller.route =
      button(@"Switch input", @selector(startRoute), 20, 24, 132);
  controller.disconnect =
      button(@"Disconnect", @selector(disconnectPeer), 158, 24, 110);
  EventTypeSpec spec = {kEventClassKeyboard, kEventHotKeyPressed};
  InstallEventHandler(GetApplicationEventTarget(), shortcutPressed, 1, &spec,
                      NULL, &controller->handler);
  NSNotificationCenter *center = NSWorkspace.sharedWorkspace.notificationCenter;
  for (NSString *notification in @[
         NSWorkspaceWillSleepNotification,
         NSWorkspaceSessionDidResignActiveNotification
       ]) {
    [center addObserver:controller
               selector:@selector(suspend:)
                   name:notification
                 object:nil];
  }
  [controller reload];
  [controller.window center];
  [controller.window makeKeyAndOrderFront:nil];
  [controller.window makeFirstResponder:nil];
}
void tks_host_message(const char *s) {
  if (controller->active < 0)
    controller.status.stringValue = [NSString stringWithUTF8String:s];
}
int tks_host_poll(void) {
  @autoreleasepool {
    NSEvent *e =
        [NSApp nextEventMatchingMask:NSEventMaskAny
                           untilDate:[NSDate dateWithTimeIntervalSinceNow:0.015]
                              inMode:NSDefaultRunLoopMode
                             dequeue:YES];
    if (e)
      [NSApp sendEvent:e];
    [NSApp updateWindows];
    if (!controller.window.visible)
      return -1;
    int result = (int)controller->action;
    controller->action = 0;
    return result;
  }
}
int tks_host_access(void) {
  return AXIsProcessTrustedWithOptions(
      (__bridge CFDictionaryRef)
          @{(__bridge NSString *)kAXTrustedCheckOptionPrompt : @YES});
}
void tks_host_local(void) { [controller local]; }
void tks_host_remove(int i) {
  if (i<0 || (NSUInteger)i>=controller->devices.count) return;
  if (controller->active == i)
    [controller local];
  if (controller->devices[i].shortcut)
    UnregisterEventHotKey(controller->devices[i].shortcut);
  controller->devices[i].shortcut = NULL;
  controller->devices[i].digit = 0;
  controller->devices[i].queue = NULL;
  controller->devices[i].name = nil;
  [controller reload];
}
void tks_host_peer(int i, unsigned number, const char *s, unsigned char grant, void *q) {
  NSString *name = [NSString stringWithUTF8String:s];
  while(controller->devices.count<=(NSUInteger)i) [controller->devices addObject:[TKSDevice new]];
  controller->devices[i].number=number;
  controller->devices[i].name = name;
  controller->devices[i].queue = q;
  controller->devices[i].grant = grant;
  NSDictionary *profile = controller.profiles[[controller profileKey:name number:number in:controller.profiles]];
  controller->devices[i].mode =
      profile ? ([profile[@"mode"] unsignedIntValue] & grant) : grant;
  [controller bind:[controller shortcutFor:controller->devices[i] in:controller.profiles] slot:i];
  [controller reload];
  if ([name isEqualToString:@"Windows test laptop"]) fprintf(stderr, "Enrolled laptop connected, shortcut %u, mode %u\n", controller->devices[i].digit, controller->devices[i].mode);
  [controller.computers selectItemWithTitle:name];
  [controller selectPeer];
  [controller.window makeFirstResponder:nil];
  controller.status.stringValue =
      @"Paired. Choose Switch input or use the shortcut. F12 returns here.";
}
void tks_host_close(void) {
  [controller local];
  for (NSUInteger i = 0; i < controller->devices.count; i++)
    tks_host_remove(i);
  if (controller->handler)
    RemoveEventHandler(controller->handler);
  [NSWorkspace.sharedWorkspace.notificationCenter removeObserver:controller];
  [[NSStatusBar systemStatusBar] removeStatusItem:controller.panel];
  [controller.window close];
  controller = nil;
}
