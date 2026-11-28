import java.io.*;
import java.net.*;
import java.util.*;
import java.util.concurrent.*;
import javax.net.ssl.*;

public class LinkTest {
    static void check(boolean ok, String what) { if (!ok) throw new AssertionError(what); }
    public static void main(String[] args) throws Exception {
        var bind = InetAddress.getByName("127.0.0.1");
        var events = new ArrayList<String>();
        try (var rx = new Link.Receiver(bind)) {
            var invite = Link.Invite.parse(rx.invite.encode());
            var server = CompletableFuture.runAsync(() -> {
                try (var conn = rx.accept()) {
                    Keys.receive(conn, (key, down) -> events.add(key + "/" + down));
                } catch (EOFException expected) { }
                catch (Exception e) { throw new CompletionException(e); }
            });
            String invalid = invite.encode().replace("127.0.0.1", "8.8.8.8");
            try { Link.Invite.parse(invalid); throw new AssertionError("Public destination"); }
            catch (IOException expected) { }
            for (String bad : List.of(invite.encode().replace(invite.pin(), "0".repeat(64)),
                                      invite.encode().replace(invite.token(), "0".repeat(32)))) {
                try (var ignored = Link.connect(Link.Invite.parse(bad))) { throw new AssertionError("Invalid invitation accepted"); }
                catch (IOException expected) { }
            }
            try (var sender = Link.connect(invite)) {
                var out = new DataOutputStream(sender.getOutputStream());
                var in = sender.getInputStream();
                for (int f : new int[]{Keys.frame(Keys.DOWN, 16), Keys.RELEASE, Keys.frame(Keys.DOWN, 65),
                    Keys.frame(Keys.UP, 65), Keys.frame(Keys.DOWN, 17)}) {
                    out.writeInt(f);
                    check(in.read() == 1, "Event acknowledgement");
                }
                long[] times = new long[2000];
                for (int i = -100; i < times.length; i++) {
                    long start = System.nanoTime();
                    out.writeInt(Keys.PING);
                    check(in.read() == 1, "Heartbeat acknowledgement");
                    if (i >= 0) times[i] = System.nanoTime() - start;
                }
                Arrays.sort(times);
                System.out.printf(Locale.ROOT, "TLS loopback RTT (2000): min %.3f ms, p50 %.3f ms, p95 %.3f ms, p99 %.3f ms%n",
                    times[0]/1e6, times[999]/1e6, times[1899]/1e6, times[1979]/1e6);
            }
            server.get(8, TimeUnit.SECONDS);
            check(events.equals(List.of("16/true","16/false","65/true","65/false","17/true","17/false")), "Held-key cleanup");
            try (var ignored = Link.connect(invite)) { throw new AssertionError("Invitation replay"); }
            catch (IOException expected) { }
        }
        System.out.println("Pairing, transport, ordering, release, replay and disconnect checks passed.");
    }
}
