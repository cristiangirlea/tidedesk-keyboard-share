#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <IOKit/hidsystem/IOLLEvent.h>

extern bool tks_host_input(const void *, int, int, int);
static const int slotCount = 4;
static const OSType hotKeySignature = 'TKS5';
static const UInt32 digitKey[] = {
    0,          kVK_ANSI_1, kVK_ANSI_2, kVK_ANSI_3, kVK_ANSI_4,
    kVK_ANSI_5, kVK_ANSI_6, kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9};
static NSString *const profilesKey = @"HostComputerProfiles";

@interface TKSHost : NSObject {
@public
  void *queues[4];
  NSString *names[4];
  unsigned modes[4], grants[4], digits[4];
  EventHotKeyRef shortcuts[4];
  EventHandlerRef handler;
  CFMachPortRef tap;
  CFRunLoopSourceRef source;
  CGPoint localCursor;
  BOOL mouseDetached;
  NSInteger active;
  NSInteger action;
}
@property NSWindow *window;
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
      key.signature != hotKeySignature || key.id >= slotCount)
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
  if (type == (CGEventType)NSEventTypeSystemDefined) {
    // Auxiliary keyboard buttons (including media keys) use system events.
    if ((host->modes[slot] & 1) && [NSEvent eventWithCGEvent:event].subtype == NX_SUBTYPE_AUX_CONTROL_BUTTONS)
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
      for (int i = 0; i < slotCount; i++)
        if (host->queues[i] && host->digits[i] &&
            digitKey[host->digits[i]] == key) {
          if (!CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat))
            [host toggle:i];
          return NULL;
        }
    }
    if (!(host->modes[slot] & 1))
      return event;
    b = type == kCGEventFlagsChanged ? modifierDown(key, flags)
                                     : type == kCGEventKeyDown;
    if (type == kCGEventFlagsChanged && key == kVK_CapsLock) {
      tks_host_input(host->queues[slot], 1, key, 1);
      b = 0;
    }
    // A missing mapping or rejected enqueue must not execute the key locally.
    tks_host_input(host->queues[slot], 1, key, b);
    return NULL;
  } else {
    if (!(host->modes[slot] & 2))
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
  tks_host_input(host->queues[slot], kind, a, b);
  return NULL;
}
@implementation TKSHost
- (NSDictionary *)profiles {
  return [[NSUserDefaults standardUserDefaults] dictionaryForKey:profilesKey]
             ?: @{};
}
- (NSInteger)selected {
  NSString *name = self.computers.titleOfSelectedItem;
  for (int i = 0; i < slotCount; i++)
    if ([names[i] isEqual:name])
      return i;
  return -1;
}
- (void)local {
  if (active >= 0) {
    tks_host_input(queues[active], 0, 0, 0);
    active = -1;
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
  if (returning || i < 0 || !queues[i] || !modes[i])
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
    CGEventTapLocation location = (modes[i] & 2) ? kCGHIDEventTap : kCGSessionEventTap;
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
  if (modes[i] & 2) {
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
  tks_host_input(queues[i], 5, 0, 0);
  CGEventTapEnable(tap, true);
  NSArray *labels = @[ @"", @"keyboard", @"mouse", @"keyboard and mouse" ];
  self.status.stringValue =
      [NSString stringWithFormat:@"Sharing %@ with %@. F12 returns here.",
                                 labels[modes[i]], names[i]];
}
- (BOOL)bind:(NSUInteger)d slot:(NSInteger)i {
  if (d < 1 || d > 9)
    return NO;
  if (shortcuts[i] && digits[i] == d)
    return YES;
  EventHotKeyID key = {hotKeySignature, (UInt32)i};
  EventHotKeyRef replacement = NULL;
  if (RegisterEventHotKey(digitKey[d], controlKey | optionKey, key,
                          GetApplicationEventTarget(), 0,
                          &replacement) != noErr)
    return NO;
  if (shortcuts[i])
    UnregisterEventHotKey(shortcuts[i]);
  shortcuts[i] = replacement;
  digits[i] = (unsigned)d;
  return YES;
}
- (void)reload {
  NSString *old = self.computers.titleOfSelectedItem;
  NSMutableOrderedSet *all = [NSMutableOrderedSet orderedSet];
  for (int i = 0; i < slotCount; i++)
    if (names[i])
      [all addObject:names[i]];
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
  NSDictionary *p = name ? self.profiles[name] : nil;
  unsigned m = i >= 0 ? modes[i] : [p[@"mode"] unsignedIntValue];
  unsigned d = i >= 0 ? digits[i] : [p[@"shortcut"] unsignedIntValue];
  [self.shortcut selectItemAtIndex:(d >= 1 && d <= 9) ? d - 1 : 0];
  self.keyboard.state =
      (m & 1) ? NSControlStateValueOn : NSControlStateValueOff;
  self.mouse.state = (m & 2) ? NSControlStateValueOn : NSControlStateValueOff;
  self.keyboard.enabled = name && (i < 0 || (grants[i] & 1));
  self.mouse.enabled = name && (i < 0 || (grants[i] & 2));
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
  NSUInteger d = self.shortcut.indexOfSelectedItem + 1;
  if (i >= 0) {
    if ((m & ~grants[i]) || ![self bind:d slot:i]) {
      self.status.stringValue =
          @"Shortcut unavailable or devices not approved.";
      return;
    }
    [self local];
    modes[i] = m;
  }
  NSMutableDictionary *all = [self.profiles mutableCopy];
  all[name] = @{@"mode" : @(m), @"shortcut" : @(d)};
  [[NSUserDefaults standardUserDefaults] setObject:all forKey:profilesKey];
  [self reload];
  self.status.stringValue = @"Computer settings saved.";
}
- (void)forgetProfile {
  NSString *name = self.computers.titleOfSelectedItem;
  if (!name)
    return;
  NSMutableDictionary *all = [self.profiles mutableCopy];
  [all removeObjectForKey:name];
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
  controller->active = -1;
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
  if (controller->active == i)
    [controller local];
  if (controller->shortcuts[i])
    UnregisterEventHotKey(controller->shortcuts[i]);
  controller->shortcuts[i] = NULL;
  controller->digits[i] = 0;
  controller->queues[i] = NULL;
  controller->names[i] = nil;
  [controller reload];
}
void tks_host_peer(int i, const char *s, unsigned char grant, void *q) {
  NSString *name = [NSString stringWithUTF8String:s];
  controller->names[i] = name;
  controller->queues[i] = q;
  controller->grants[i] = grant;
  NSDictionary *profile = controller.profiles[name];
  controller->modes[i] =
      profile ? ([profile[@"mode"] unsignedIntValue] & grant) : grant;
  if (![controller bind:[profile[@"shortcut"] unsignedIntValue] slot:i]) {
    for (int d = 1; d <= 9; d++)
      if ([controller bind:d slot:i])
        break;
  }
  [controller reload];
  [controller.computers selectItemWithTitle:name];
  [controller selectPeer];
  [controller.window makeFirstResponder:nil];
  controller.status.stringValue =
      @"Paired. Choose Switch input or use the shortcut. F12 returns here.";
}
void tks_host_close(void) {
  [controller local];
  for (int i = 0; i < slotCount; i++)
    tks_host_remove(i);
  if (controller->handler)
    RemoveEventHandler(controller->handler);
  [NSWorkspace.sharedWorkspace.notificationCenter removeObserver:controller];
  [controller.window close];
  controller = nil;
}
