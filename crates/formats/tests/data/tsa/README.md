# A fake time-stamp service, for tests only (D627)

Made once, on 2026-12-05, with `openssl` (LibreSSL 3.3.6): `ca.pem`/`ca.der`, a test root (its key thrown away);
`tsa.pem`/`tsa.der`, the service's certificate it signed (P-256, extended key usage `timeStamping`, critical);
`tsa.key.hex`, that certificate's private key (32 bytes, hex). The key signs only test tokens: nothing real trusts this
root. Tests and the fake service (`onedesk_formats::tsa::testing`) use them; they never reach the internet.
