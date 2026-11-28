import javax.swing.*;
import java.awt.event.KeyEvent;
import java.io.DataOutputStream;
import java.net.InetAddress;
import java.util.concurrent.*;

/** Only run on a dedicated, isolated X test display. */
public final class DesktopTest {
    public static void main(String[] args) throws Exception {
        if (!"1".equals(System.getenv("TKS_ISOLATED_DISPLAY"))) throw new IllegalStateException("Private X display required");
        var text = new JTextField(16);
        var frame = new JFrame("Keyboard Share test target");
        try {
            SwingUtilities.invokeAndWait(() -> {
                frame.add(text); frame.pack(); frame.setVisible(true); text.requestFocusInWindow();
            });
            for (int i=0; i<100 && !text.isFocusOwner(); i++) Thread.sleep(25);
            if (!text.isFocusOwner()) throw new AssertionError("Test target did not get focus.");
            try (var rx = new Link.Receiver(InetAddress.getByName("127.0.0.1"))) {
                var server = CompletableFuture.runAsync(() -> {
                    try (var socket = rx.accept(); var desktop = Keys.desktop()) { Keys.receive(socket, desktop); }
                    catch (java.io.EOFException expected) { }
                    catch (Exception e) { throw new CompletionException(e); }
                });
                try (var tx = Link.connect(rx.invite)) {
                    var out = new DataOutputStream(tx.getOutputStream());
                    for (int f : new int[]{Keys.frame(Keys.DOWN,KeyEvent.VK_SHIFT),Keys.frame(Keys.DOWN,KeyEvent.VK_A),
                        Keys.frame(Keys.UP,KeyEvent.VK_A),Keys.RELEASE,Keys.frame(Keys.DOWN,KeyEvent.VK_B),Keys.frame(Keys.UP,KeyEvent.VK_B)}) {
                        out.writeInt(f); if (tx.getInputStream().read()!=1) throw new AssertionError();
                    }
                }
                server.get(5,TimeUnit.SECONDS);
            }
            new java.awt.Robot().waitForIdle();
            SwingUtilities.invokeAndWait(() -> {
                if (!"Ab".equals(text.getText())) throw new AssertionError("Unexpected text: " + text.getText());
            });
            System.out.println("TLS to X11 desktop typing and modifier release passed.");
        } finally { SwingUtilities.invokeAndWait(frame::dispose); }
    }
}
