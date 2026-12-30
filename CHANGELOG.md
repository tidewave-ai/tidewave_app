# Changelog

## v1.3.0 (2026-12-30)

* Support ACP protocol version 2
* Flush exclusive writes before responding

## v1.2.1 (2026-12-05)

* Notarize and staple macOS DMGs

## v1.2.0 (2026-12-03)

* Require x-tidewave-proxy header on /proxy and sandbox responses, so proxy requests cannot be opened in browsers (thanks to @kta1kri for the report)

## v1.1.0 (2026-09-15)

* Support content hash check on write endpoint

## v1.0.0 (2026-07-07)

* Add endpoint for local directories and cli info meta tag

## v0.4.6 (2026-08-13)

* Fix session/close handling
* Namespace proxy request IDs in relay to avoid conflict in browser requests
* Rename Tidewave to Tidewave IDE
* Remove recording routes

## v0.4.5 (2026-06-30)

* Strip PYTHONHOME AND PYTHONPATH from AppImage
* Forward messages without sessionId to all connected clients
* Use `wsl_distro` instead of `is_wsl`
* Address race conditions on ACP and MCP after Codex review

## v0.4.4 (2026-05-05)

* Add port information to `/about` route
* Only serve `OFFLINE_HTML` on `/`
* Rename "Settings" to "Configuration"
* Allow tidewave to be mounted only on same origin iframes

## v0.4.3 (2026-04-16)

* Add /move endpoint

## v0.4.2 (2026-04-13)

* Support running as a PWA
* Add /copy endpoint

## v0.4.1 (2026-04-08)

* Add routes for /stat and /listdir
* Provide a POST version for /about and /download

## v0.4.0 (2026-03-27)

* Add channel for video mode recordings
* Remove old ACP WebSocket code

## v0.3.8 (2026-03-19)

* Add support for extracting full archives (required for some future ACP integrations)
* Support handling of session/close in the ACP proxy

## v0.3.7 (2026-03-05)

* Terminate ACP processes if there's no client connected for more than 1 minute and the agent supports resuming sessions

## v0.3.6 (2026-03-03)

* Fix terminal windows opening on Windows when doing WSL path translation

## v0.3.5 (2026-02-17)

* Fix `xdg-open` in appimage
* Return Windows path information when running on WSL on Windows
* Add "Launch at Login" feature
* Add terminal support

## v0.3.4 (2026-02-10)

* Add file system watching endpoint
* Add /delete, /mmkdir, and /listdir endpoints

## v0.3.3 (2026-01-26)

* Handle WSL for /download endpoint

## v0.3.2 (2026-01-23)

* Allow extracting in /download endpoint

## v0.3.1 (2026-01-21)

* Add /download and /check-origin endpoint
* Return sytem info on /about

## v0.3.0 (2026-01-14)

* Allow `allowed_origins` to be set in the toml config file
* Add support for ACP fork and resume
* Track spawned processes and terminate them on exit (this uses process groups on Unix-like systems and job objects on Windows)
* Properly buffer ACP prompt responses while the client is disconnected and fix buffer race condition

## v0.2.7 (2025-12-10)

* Return CORS headers at /about

## v0.2.6 (2025-12-07)

* Fix write and stat endpoints on WSL
* Reopening the app opens the browser
* Display error dialog when we can't open url

## v0.2.5 (2025-12-02)

* Also serve Tidewave at *.localhost if scheme+port matches

## v0.2.4 (2025-11-27)

* Add more detailed output when ACP fails to initialize
* Do not forward app-specific env variables downstream

## v0.2.3 (2025-11-25)

* Allow `*.localhost` access
* Fix code signing on Windows

## v0.2.2 (2025-11-19)

* Fix invalid version number on 0.2.1 release
* Prepare WSL detection for Tidewave client

## v0.2.1 (2025-11-19)

* Add ARM64 AppImage build for Linux
* Ensure origin check runs for all routes

## v0.2.0 (2025-11-11)

* Cancel ACP sessions when client disconnects but doesn't reconnect
* Add hotkeys for menu items on macOS
* Add TLS support (configurable in the config file)
* Ensure custom certificates can be used properly on all platforms
* Allow the client to restart ACP agents when necessary

## v0.1.0 (2025-10-31)

Initial release.
