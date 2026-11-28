import javax.net.ssl.SSLSocket;
import java.awt.Robot;
import java.awt.event.KeyEvent;
import java.io.*;
import java.util.*;
import java.util.concurrent.*;

final class Keys {
    static final int PING = 0, DOWN = 1, UP = 2, RELEASE = 3;
    interface Output extends Closeable {
        void key(int code, boolean down);
        default void close() { }
    }
    static Output desktop() throws Exception {
        if ("wayland".equalsIgnoreCase(System.getenv("XDG_SESSION_TYPE")))
            return new Portal();
        Robot robot = new Robot();
        robot.setAutoDelay(0);
        return (code, down) -> { if (down) robot.keyPress(code); else robot.keyRelease(code); };
    }
    static final Set<Integer> CODES = new HashSet<>();
    static {
        for (var f : KeyEvent.class.getFields()) {
            if (f.getName().startsWith("VK_") && f.getType() == int.class)
                try { CODES.add(f.getInt(null)); } catch (IllegalAccessException e) { throw new AssertionError(e); }
        }
        CODES.remove(KeyEvent.VK_UNDEFINED);
    }
    static int frame(int op, int key) { return (op << 24) | key; }
    static void release(Set<Integer> held, Output output) {
        for (int key : held) output.key(key, false);
        held.clear();
    }
    static void receive(SSLSocket socket, Output output) throws IOException {
        Set<Integer> held = new LinkedHashSet<>();
        var in = new DataInputStream(socket.getInputStream());
        var ack = socket.getOutputStream();
        try {
            while (true) {
                int frame = in.readInt(), op = frame >>> 24, key = frame & 0xffffff;
                if (frame == RELEASE) release(held, output);
                else if (frame != PING) {
                    if ((op != DOWN && op != UP) || !CODES.contains(key)) throw new IOException("Invalid key event.");
                    if (op == DOWN) {
                        try { output.key(key, true); held.add(key); }
                        catch (IllegalArgumentException ignored) { /* Unsupported on this OS. */ }
                    } else if (held.remove(key)) output.key(key, false);
                }
                ack.write(1);
            }
        } finally { release(held, output); }
    }
    static final class Sender implements Closeable {
        final SSLSocket socket;
        final ArrayBlockingQueue<Integer> queue = new ArrayBlockingQueue<>(128);
        Sender(SSLSocket socket) { this.socket = socket; }
        void send(int frame) {
            if (!queue.offer(frame)) close();
        }
        void run() throws Exception {
            Thread reader = Thread.startVirtualThread(() -> {
                try { while (socket.getInputStream().read() == 1) { } }
                catch (IOException ignored) { }
                finally { close(); }
            });
            try {
                var out = new DataOutputStream(socket.getOutputStream());
                while (!socket.isClosed()) {
                    Integer f = queue.poll(500, TimeUnit.MILLISECONDS);
                    out.writeInt(f == null ? PING : f);
                }
            } finally { close(); reader.join(); }
        }
        public void close() {
            try { socket.close(); } catch (IOException ignored) { }
        }
    }
}
