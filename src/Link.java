import javax.net.ssl.*;
import java.io.*;
import java.net.*;
import java.nio.file.*;
import java.security.*;
import java.security.cert.X509Certificate;
import java.util.*;
import java.util.concurrent.TimeUnit;

final class Link {
    static final SecureRandom RANDOM = new SecureRandom();
    static final HexFormat HEX = HexFormat.of();
    static final int TIMEOUT = 4500;
    static final String PROTOCOL = "tidedesk-keyboard/1";

    static boolean local(InetAddress a) {
        return a instanceof Inet4Address && (a.isSiteLocalAddress() || a.isLinkLocalAddress() || a.isLoopbackAddress());
    }
    static List<InetAddress> interfaces() throws IOException {
        List<InetAddress> result = new ArrayList<>();
        for (var nic : Collections.list(NetworkInterface.getNetworkInterfaces())) {
            if (!nic.isUp()) continue;
            for (var a : Collections.list(nic.getInetAddresses()))
                if (local(a) && !a.isLoopbackAddress()) result.add(a);
        }
        return result;
    }
    record Invite(InetAddress address, int port, String pin, String token) {
        String encode() { return String.join("/", "TKS1", address.getHostAddress(), "" + port, pin, token); }
        static Invite parse(String value) throws IOException {
            String[] p = value.strip().split("/", -1);
            if (p.length != 5 || !p[0].equals("TKS1") || !p[1].matches("[0-9]{1,3}(\\.[0-9]{1,3}){3}")
                || !p[2].matches("[0-9]{1,5}") || !p[3].matches("[0-9a-f]{64}") || !p[4].matches("[0-9a-f]{32}"))
                throw new IOException("Invalid invitation.");
            var a = InetAddress.getByName(p[1]);
            int port = Integer.parseInt(p[2]);
            if (!local(a) || port < 1 || port > 65535) throw new IOException("Invalid local address or port.");
            return new Invite(a, port, p[3], p[4]);
        }
    }
    static byte[] hash(byte[] bytes) throws GeneralSecurityException {
        return MessageDigest.getInstance("SHA-256").digest(bytes);
    }
    record Identity(SSLContext context, String pin) {}
    static Identity identity() throws Exception {
        Path tmp = Files.createTempDirectory("tidedesk-keyboard-");
        Path store = tmp.resolve("session.p12");
        byte[] secret = new byte[32];
        RANDOM.nextBytes(secret);
        String pass = HEX.formatHex(secret);
        try {
            boolean win = System.getProperty("os.name").startsWith("Windows");
            Path keytool = Path.of(System.getProperty("java.home"), "bin", win ? "keytool.exe" : "keytool");
            var cmd = new ProcessBuilder(keytool.toString(), "-genkeypair", "-alias", "session",
                "-dname", "CN=TideDesk Keyboard Share", "-keyalg", "EC", "-groupname", "secp256r1",
                "-validity", "1", "-storetype", "PKCS12", "-keystore", store.toString(),
                "-storepass:env", "TKS_SESSION_PASSWORD", "-noprompt");
            cmd.environment().put("TKS_SESSION_PASSWORD", pass);
            var process = cmd.redirectError(ProcessBuilder.Redirect.DISCARD).start();
            if (!process.waitFor(20, TimeUnit.SECONDS)) {
                process.destroyForcibly().waitFor();
                throw new IOException("Session identity creation timed out.");
            }
            if (process.exitValue() != 0) throw new IOException("Could not create the session identity.");
            KeyStore keys = KeyStore.getInstance("PKCS12");
            try (var in = Files.newInputStream(store)) { keys.load(in, pass.toCharArray()); }
            var km = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm());
            km.init(keys, pass.toCharArray());
            var ctx = SSLContext.getInstance("TLSv1.3");
            ctx.init(km.getKeyManagers(), null, RANDOM);
            return new Identity(ctx, HEX.formatHex(hash(keys.getCertificate("session").getEncoded())));
        } finally {
            Files.deleteIfExists(store);
            Files.deleteIfExists(tmp);
        }
    }

    static final class Receiver implements Closeable {
        final SSLServerSocket listener;
        final Invite invite;
        volatile SSLSocket peer;
        volatile boolean closed;
        Receiver(InetAddress address) throws Exception {
            if (!local(address)) throw new IOException("Select a local interface.");
            Identity id = identity();
            listener = (SSLServerSocket) id.context.getServerSocketFactory().createServerSocket(0, 4, address);
            listener.setEnabledProtocols(new String[]{"TLSv1.3"});
            listener.setSoTimeout(1000);
            byte[] token = new byte[16];
            RANDOM.nextBytes(token);
            invite = new Invite(address, listener.getLocalPort(), id.pin, HEX.formatHex(token));
        }
        SSLSocket accept() throws IOException {
            long deadline = System.nanoTime() + TimeUnit.MINUTES.toNanos(5);
            while (!closed && System.nanoTime() < deadline) {
                SSLSocket socket;
                try { socket = (SSLSocket) listener.accept(); }
                catch (SocketTimeoutException idle) { continue; }
                boolean admitted = false;
                try {
                    peer = socket;
                    if (closed || !local(socket.getInetAddress())) continue;
                    setup(socket);
                    byte[] proof = new byte[16];
                    new DataInputStream(socket.getInputStream()).readFully(proof);
                    if (!MessageDigest.isEqual(proof, HEX.parseHex(invite.token))) continue;
                    socket.getOutputStream().write(1);
                    listener.close();
                    admitted = true;
                    return socket;
                } catch (IOException ignored) {
                    // Invalid or incomplete handshakes never reach the input handler.
                } finally { if (!admitted) socket.close(); }
            }
            throw new IOException("Invitation expired or stopped.");
        }
        public void close() throws IOException {
            closed = true;
            listener.close();
            SSLSocket s = peer;
            if (s != null) s.close();
        }
    }
    static void setup(SSLSocket socket) throws IOException {
        socket.setTcpNoDelay(true);
        socket.setSoTimeout(TIMEOUT);
        var params = socket.getSSLParameters();
        params.setProtocols(new String[]{"TLSv1.3"});
        params.setApplicationProtocols(new String[]{PROTOCOL});
        socket.setSSLParameters(params);
        socket.startHandshake();
        if (!PROTOCOL.equals(socket.getApplicationProtocol())) throw new IOException("Wrong application.");
    }
    static SSLSocket connect(Invite invite) throws Exception {
        X509TrustManager trust = new X509TrustManager() {
            public X509Certificate[] getAcceptedIssuers() { return new X509Certificate[0]; }
            public void checkClientTrusted(X509Certificate[] c, String auth) throws java.security.cert.CertificateException {
                throw new java.security.cert.CertificateException("Unexpected client verification.");
            }
            public void checkServerTrusted(X509Certificate[] c, String auth) throws java.security.cert.CertificateException {
                try {
                    if (c.length == 1 && MessageDigest.isEqual(hash(c[0].getEncoded()), HEX.parseHex(invite.pin))) return;
                } catch (GeneralSecurityException ignored) { }
                throw new java.security.cert.CertificateException("Receiver identity does not match the invitation.");
            }
        };
        SSLContext ctx = SSLContext.getInstance("TLSv1.3");
        ctx.init(null, new TrustManager[]{trust}, RANDOM);
        SSLSocket socket = (SSLSocket) ctx.getSocketFactory().createSocket();
        try {
            socket.connect(new InetSocketAddress(invite.address, invite.port), TIMEOUT);
            setup(socket);
            socket.getOutputStream().write(HEX.parseHex(invite.token));
            if (socket.getInputStream().read() != 1) throw new IOException("Invitation rejected.");
            return socket;
        } catch (Exception e) { socket.close(); throw e; }
    }
}
