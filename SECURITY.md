# Security Policy

## Reporting a Vulnerability

If you discover a security issue in Mirante4D, please report it privately rather than opening a public issue:

- Use GitHub's private vulnerability reporting form on this repository (**Security → Advisories → Report a vulnerability**).
- Include the Mirante4D version, your operating system, and clear steps to reproduce the issue.

## VR Streaming Security Model

Mirante4D's optional VR / Passthrough AR mode runs a local HTTPS and WebSocket (`wss://`) server on your computer so a VR headset on the same Wi-Fi network can connect without installing a headset app:

- The server binds only while a VR session is active and generates a local self-signed TLS certificate (`key.der` is stored with owner-only `0600` permissions on Unix).
- Pairing requires a fresh 6-digit PIN displayed in the desktop app, with rate limiting on invalid attempts, a cap on concurrent connections, and protection against unauthenticated session takeover.
- VR streaming is designed strictly for trusted local networks (LAN / local Wi-Fi). Do not expose the VR port to the public internet.
