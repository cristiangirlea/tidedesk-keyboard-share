import javax.swing.*;
import java.awt.*;
import java.awt.datatransfer.StringSelection;
import java.awt.event.*;
import java.io.*;
import java.net.*;
import java.util.concurrent.atomic.AtomicBoolean;

public final class KeyboardShare {
    final JFrame window = new JFrame("TideDesk Keyboard Share");
    final JLabel status = new JLabel("Keyboard is local.");
    final JButton receive = new JButton("Receive on this computer");
    final JButton connect = new JButton("Use an invitation");
    final JButton type = new JButton("Type on the other computer");
    final JButton stop = new JButton("Disconnect");
    final JButton copy = new JButton("Copy invitation");
    final JButton add = new JButton("Connect another computer");
    final KeyEventDispatcher dispatcher = this::dispatch;
    final JTextField invitation = new JTextField(36);
    final JPanel body = new JPanel(new GridLayout(0, 1, 0, 7));
    Keys.Sender sender;
    volatile Closeable connection;
    final AtomicBoolean cancelled = new AtomicBoolean();
    boolean typing;
    String target;

    KeyboardShare() {
        window.setIconImage(new ImageIcon(KeyboardShare.class.getResource("/tidedesk-256.png")).getImage());
        body.setBorder(BorderFactory.createEmptyBorder(18, 20, 18, 20));
        for (Component c : new Component[]{status, receive, connect, invitation, copy, type, add, stop}) body.add(c);
        window.setContentPane(body);
        window.setDefaultCloseOperation(JFrame.DO_NOTHING_ON_CLOSE);
        window.addWindowListener(new WindowAdapter() {
            public void windowClosing(WindowEvent e) {
                cancel();
                KeyboardFocusManager.getCurrentKeyboardFocusManager().removeKeyEventDispatcher(dispatcher);
                window.dispose();
            }
        });
        window.addWindowFocusListener(new WindowAdapter() {
            public void windowLostFocus(WindowEvent e) { local(); }
        });
        KeyboardFocusManager.getCurrentKeyboardFocusManager().addKeyEventDispatcher(dispatcher);
        add.addActionListener(e -> new KeyboardShare().connect());
        receive.addActionListener(e -> receive());
        connect.addActionListener(e -> connect());
        copy.addActionListener(e -> Toolkit.getDefaultToolkit().getSystemClipboard()
            .setContents(new StringSelection(invitation.getText()), null));
        type.addActionListener(e -> {
            if (sender == null) return;
            typing = true;
            status.setText("Typing on " + target + "   •   F12 returns here");
            type.setEnabled(false);
            window.requestFocus();
        });
        stop.addActionListener(e -> cancel());
        invitation.setEditable(false);
        idle("Keyboard is local.");
        window.pack();
        window.setMinimumSize(new Dimension(460, 280));
        window.setLocationByPlatform(true);
        window.setVisible(true);
    }
    boolean dispatch(KeyEvent event) {
        if (!typing || !window.isFocused() || sender == null) return false;
        if (event.getKeyCode() == KeyEvent.VK_F12) {
            if (event.getID() == KeyEvent.KEY_PRESSED) local();
        } else if (event.getID() != KeyEvent.KEY_TYPED && Keys.CODES.contains(event.getKeyCode())) {
            int op = event.getID() == KeyEvent.KEY_PRESSED ? Keys.DOWN : Keys.UP;
            sender.send(Keys.frame(op, event.getKeyCode()));
        }
        return true;
    }
    void local() {
        if (!typing) return;
        typing = false;
        if (sender != null) sender.send(Keys.RELEASE);
        type.setEnabled(sender != null);
        status.setText("Keyboard is local.");
    }
    void idle(String message) {
        sender = null;
        typing = false;
        connection = null;
        type.setEnabled(false);
        stop.setEnabled(false);
        add.setEnabled(false);
        receive.setEnabled(true);
        connect.setEnabled(true);
        clearInvitation();
        status.setText(message);
    }
    void clearInvitation() { invitation.setText(""); copy.setEnabled(false); }
    void cancel() {
        local();
        cancelled.set(true);
        Closeable c = connection;
        if (c != null) Thread.startVirtualThread(() -> { try { c.close(); } catch (IOException ignored) { } });
    }
    interface Work { void run() throws Exception; }
    void start(Work work) {
        cancelled.set(false);
        receive.setEnabled(false);
        connect.setEnabled(false);
        stop.setEnabled(true);
        status.setText("Starting session…");
        Thread.startVirtualThread(() -> {
            String end = "Session ended. Keyboard is local.";
            try { work.run(); }
            catch (Exception ex) {
                if (!cancelled.get() && !(ex instanceof EOFException))
                    end = "Session ended: " + java.util.Objects.toString(ex.getMessage(), ex.getClass().getSimpleName());
            }
            String message = end;
            SwingUtilities.invokeLater(() -> idle(message));
        });
    }
    void receive() {
        try {
            var available = Link.interfaces();
            if (available.isEmpty()) throw new IOException("Connect to a private IPv4 network first.");
            String[] options = available.stream().map(InetAddress::getHostAddress).toArray(String[]::new);
            String selection = (String) JOptionPane.showInputDialog(window, "Receive on which local address?",
                "Create invitation", JOptionPane.QUESTION_MESSAGE, null, options, options[0]);
            if (selection == null) return;
            start(() -> {
                try (var desktop = Keys.desktop();
                     var receiver = new Link.Receiver(InetAddress.getByName(selection))) {
                    connection = () -> { desktop.close(); receiver.close(); };
                    if (cancelled.get()) return;
                    if (desktop instanceof Portal portal) portal.approve();
                    SwingUtilities.invokeLater(() -> {
                        invitation.setText(receiver.invite.encode());
                        copy.setEnabled(true);
                        status.setText("Give this 5-minute invitation only to your sender.");
                    });
                    try (var socket = receiver.accept()) {
                        SwingUtilities.invokeLater(() -> {
                            clearInvitation();
                            status.setText("Receiving from " + socket.getInetAddress().getHostAddress());
                        });
                        Keys.receive(socket, desktop);
                    }
                }
            });
        } catch (Exception ex) { status.setText(ex.getMessage()); }
    }
    void connect() {
        String value = JOptionPane.showInputDialog(window, "Paste the invitation from the receiving computer.");
        if (value == null) return;
        try {
            var invite = Link.Invite.parse(value);
            start(() -> {
                try (var link = new Keys.Sender(Link.connect(invite))) {
                    connection = link;
                    if (cancelled.get()) return;
                    SwingUtilities.invokeLater(() -> {
                        sender = link;
                        target = invite.address().getHostAddress();
                        window.setTitle("TideDesk Keyboard Share • " + target);
                        add.setEnabled(true);
                        type.setEnabled(true);
                        status.setText("Connected to " + target + ". Keyboard is local.");
                    });
                    link.run();
                }
            });
        } catch (Exception ex) { status.setText(ex.getMessage()); }
    }
    public static void main(String[] args) {
        SwingUtilities.invokeLater(() -> {
            try { UIManager.setLookAndFeel(UIManager.getSystemLookAndFeelClassName()); }
            catch (Exception ignored) { }
            new KeyboardShare();
        });
    }
}
