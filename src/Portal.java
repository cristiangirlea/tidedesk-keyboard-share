import static java.awt.event.KeyEvent.*;
import java.io.*;
import java.nio.charset.StandardCharsets;

final class Portal implements Keys.Output {
    final Process helper;
    final BufferedReader reply;
    final PrintWriter commands;

    Portal() throws IOException {
        String code;
        try (var resource = Portal.class.getResourceAsStream("/portal.py")) {
            code = new String(resource.readAllBytes(), StandardCharsets.UTF_8);
        }
        helper = new ProcessBuilder("/usr/bin/python3", "-u", "-c", code).start();
        reply = helper.inputReader(StandardCharsets.UTF_8);
        commands = new PrintWriter(helper.outputWriter(StandardCharsets.UTF_8), true);
    }
    void approve() throws IOException {
        if (!"READY".equals(reply.readLine()))
            throw new IOException("Ubuntu did not grant keyboard access. Check the desktop portal and python3-gi.");
    }
    static int symbol(int k) {
        if (k >= VK_A && k <= VK_Z) return k + 32;
        if (k >= VK_0 && k <= VK_9) return k;
        if (k >= VK_F1 && k <= VK_F12) return 0xffbe + k - VK_F1;
        if (k >= VK_NUMPAD0 && k <= VK_NUMPAD9) return 0xffb0 + k - VK_NUMPAD0;
        return switch (k) {
            case VK_SHIFT -> 0xffe1; case VK_CONTROL -> 0xffe3; case VK_ALT -> 0xffe9;
            case VK_ALT_GRAPH -> 0xfe03; case VK_META, VK_WINDOWS -> 0xffeb;
            case VK_BACK_SPACE -> 0xff08; case VK_TAB -> 0xff09; case VK_ENTER -> 0xff0d;
            case VK_ESCAPE -> 0xff1b; case VK_HOME -> 0xff50; case VK_LEFT -> 0xff51;
            case VK_UP -> 0xff52; case VK_RIGHT -> 0xff53; case VK_DOWN -> 0xff54;
            case VK_PAGE_UP -> 0xff55; case VK_PAGE_DOWN -> 0xff56; case VK_END -> 0xff57;
            case VK_DELETE -> 0xffff; case VK_INSERT -> 0xff63; case VK_CAPS_LOCK -> 0xffe5;
            case VK_SPACE, VK_COMMA, VK_PERIOD, VK_SLASH, VK_SEMICOLON, VK_EQUALS,
                 VK_OPEN_BRACKET, VK_BACK_SLASH, VK_CLOSE_BRACKET, VK_MINUS -> k;
            case VK_QUOTE -> 39; case VK_BACK_QUOTE -> 96;
            default -> 0;
        };
    }
    public void key(int code, boolean down) {
        int sym = symbol(code);
        if (sym == 0) throw new IllegalArgumentException();
        commands.println(sym + (down ? " 1" : " 0"));
        try {
            if (!"OK".equals(reply.readLine())) throw new IOException("Ubuntu keyboard session ended.");
        } catch (IOException e) { throw new UncheckedIOException(e); }
    }
    public void close() { helper.destroyForcibly(); }
}
