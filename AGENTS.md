# JACK development

- Target Windows 11 x64. Keep Rust, GPUI, Core Audio and NSIS independently buildable from this tree. Read docs/development.md before changing the build.
- Treat the original JACK dark UI, icons and interactions as the visual reference. Use the LTAC palette and native window edge. Retain the custom title area with minimize and close.
- Keep exactly Gaming, Chat and Media. Unknown or ambiguous identities default to Gaming. A manual assignment takes priority.
- Use src/motion.rs for native timing. Keep reduced motion immediate and stop requesting frames after settling.
- Use a dev build and --demo for native functionality. Use --observe for read-only device inspection. Tests must never change system audio. Only run write diagnostics on an explicitly authorized test system.
- When the user says they will verify a UI change, edit source only. Do not run UI tests, build, launch or restart applications.
- For UI-only work in a legacy checkout, use the already running web preview without starting a native app. Always convert CSS durations and delays using cssTimeMs from desktop/src/motion-time.ts before JavaScript consumes them. Preserve 0ms and 0s. Never use bare parseFloat. Check units in both the source and built CSS.
- Run the locked checks in docs/development.md for release work. Publish a GitHub release only when explicitly requested by the user. Require successful signing and signature verification before publication. Never bypass these checks. After triggering the release, do not monitor its progress unless the user asks.
- Before committing or pushing, inspect the exact release tree for sensitive data. Never commit or push private keys, credentials, tokens, local profiles, or private handoff files. Use GitHub Actions secrets for release signing and retain only the public verification key in the app.
- After every completed change, build and deliver the Windows x64 NSIS installer that supports in-place installation over an existing JACK installation. Preserve settings and graceful shutdown of the installed copy. Link the newly verified Setup.exe in the final response. Skip building only when the user requests source-only work or explicitly says they will verify a UI change.
