# TLS 1.3 transport probe

This is a non-distributable, localhost-only diagnostic. It does not change the app transport. The probe checks the actual negotiated TLS 1.3 AES-128-GCM, AES-256-GCM, and ChaCha20-Poly1305 cipher suites independently, using X25519MLKEM768 hybrid TLS key agreement in both cases. It accepts a configured test viewer certificate, rejects an unrelated certificate and a classical-only peer, and sends the payload only after TLS handshake completion. There is no plaintext fallback or TLS early data.

Admission to a future product transport additionally requires pairing with authenticated key verification in both directions, safe storage and re-pairing, and integration tests that cover video, input and control on Windows and the viewer. Classical identity signatures in this probe are not post-quantum authentication. QUIC and direct USB need separate tests, and are not enabled here.

Protocol references: [TLS 1.3](https://www.rfc-editor.org/info/rfc9846), [hybrid key agreement](https://www.rfc-editor.org/info/rfc10024).
