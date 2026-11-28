#import <AppKit/AppKit.h>

static NSWindow *statusWindow;
static NSString *text(const char *s) { return [NSString stringWithUTF8String:s]; }

void tks_app_init(void) {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
    [NSApp finishLaunching];
    [NSApp activateIgnoringOtherApps:YES];
}
static NSAlert *dialog(const char *title, const char *message) {
    NSAlert *alert = [[NSAlert alloc] init];
    alert.messageText = text(title);
    alert.informativeText = text(message);
    return alert;
}
// Returns the selected index, or -1 for Cancel.
int tks_choose(const char *title, const char *message, const char **items, int count, const char *action) {
    @autoreleasepool {
        NSAlert *alert = dialog(title,message);
        NSPopUpButton *choices = [[NSPopUpButton alloc] initWithFrame:NSMakeRect(0,0,330,28) pullsDown:NO];
        for (int i=0; i<count; i++) [choices addItemWithTitle:text(items[i])];
        alert.accessoryView = choices;
        [alert addButtonWithTitle:text(action)];
        [alert addButtonWithTitle:@"Cancel"];
        return [alert runModal] == NSAlertFirstButtonReturn ? (int)choices.indexOfSelectedItem : -1;
    }
}
char *tks_address(void) {
    @autoreleasepool {
        NSAlert *alert=dialog("Find a host","Make the host visible, then enter its LAN IPv4 address.");
        NSTextField *field=[[NSTextField alloc] initWithFrame:NSMakeRect(0,0,280,24)];
        alert.accessoryView=field;
        alert.window.initialFirstResponder=field;
        [alert addButtonWithTitle:@"Find Host"]; [alert addButtonWithTitle:@"Cancel"];
        return [alert runModal]==NSAlertFirstButtonReturn ? strdup(field.stringValue.UTF8String) : NULL;
    }
}
void tks_free(char *p) { free(p); }
int tks_confirm(const char *code, const char *message) {
    @autoreleasepool {
        NSAlert *alert=dialog(code,message);
        [alert addButtonWithTitle:@"Codes Match"]; [alert addButtonWithTitle:@"Decline"];
        return [alert runModal]==NSAlertFirstButtonReturn;
    }
}
void tks_error(const char *message) {
    @autoreleasepool { [dialog("TideDesk Keyboard Share",message) runModal]; }
}
void tks_status(const char *message) {
    @autoreleasepool {
        statusWindow=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,400,135)
            styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable backing:NSBackingStoreBuffered defer:NO];
        statusWindow.releasedWhenClosed=NO;
        statusWindow.title=@"TideDesk Keyboard Share";
        NSTextField *label=[NSTextField wrappingLabelWithString:text(message)];
        label.frame=NSMakeRect(24,58,352,53); [statusWindow.contentView addSubview:label];
        NSButton *button=[NSButton buttonWithTitle:@"Disconnect" target:statusWindow action:@selector(performClose:)];
        [button sizeToFit]; [button setFrameOrigin:NSMakePoint(24,18)]; [statusWindow.contentView addSubview:button];
        [statusWindow center]; [statusWindow makeKeyAndOrderFront:nil];
    }
}
int tks_closed(void) {
    @autoreleasepool {
        NSEvent *event;
        while ((event=[NSApp nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate distantPast]
                  inMode:NSDefaultRunLoopMode dequeue:YES])) [NSApp sendEvent:event];
        [NSApp updateWindows];
        return statusWindow && !statusWindow.visible;
    }
}
