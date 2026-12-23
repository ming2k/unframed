# IPC Protocol Reference

This document outlines the inter-process communication (IPC) protocol supported by Unframed (`ufm`).

---

## 1. Transport Layer

Unframed establishes a stream-oriented UNIX domain socket (`AF_UNIX`, `SOCK_STREAM`) bound at startup.

### Socket Location Precedence & Security

Sockets are resolved and created in the following order:
1. `$XDG_RUNTIME_DIR/ufm-$PID.sock` (and `unframed-$PID.sock`)
2. Fallback: `/tmp/ufm-$UID/ufm-$PID.sock` (and `unframed-$PID.sock`), inside a verified non-symlink `0700` per-UID directory owned by the process UID

All bound sockets are restricted to owner-only permissions (`0600`), symlinks at the target path are refused, single command lines are capped at 16 KiB, client reads time out after 5 seconds, and concurrent client handler threads are bounded to 16.

---

## 2. Framing & Protocol Semantics

- **Encoding**: UTF-8 plain text.
- **Framing**: Line-delimited (`\n`).
- **Direction**: Unidirectional command ingestion. Clients write a command line and may close immediately.
- **Thread Safety**: Sockets are serviced by worker threads. Each received command enqueues onto the app's `mpsc` channel and wakes the Wayland main loop via `optics_app::Application::post(optics_app::Application::request_frame)`.

```text
┌──────────────────────┐                     ┌───────────────────────────┐
│     ufm-msg (CLI)    │                     │        ufm (Host)         │
└──────────┬───────────┘                     └─────────────┬─────────────┘
           │                                               │
           │  connect(AF_UNIX, "ufm-$PID.sock")           │
           ├──────────────────────────────────────────────>│
           │                                               │
           │  write("next 1\n")                            │
           ├──────────────────────────────────────────────>│
           │                                               │ [Worker Thread]
           │  close()                                      │  parse line
           ├──────────────────────────────────────────────>│  Application::post(request_frame)
           │                                               │
           ▼                                               ▼ [Main Loop]
                                                             execute_command("next 1")
                                                             record & present
```

---

## 3. Environment Variable Injection Contract

Commands executed via the `exec` command spawn `/bin/sh -c "<cmd>"` with the following environment variables:

| Variable Name | Type | Description |
| :--- | :--- | :--- |
| `ufm_pid` / `unframed_pid` | String (integer) | Process ID of the viewer. |
| `ufm_current_file` | String | Path to the active image, or empty string if no image loaded. |
| `ufm_format` | String | Detected format name (e.g., `PNG`, `SVG`, `PPM`, `GIF`). |
| `ufm_scaling_mode` | String | Current mode: `none`, `shrink`, `full`, or `crop`. |
| `ufm_upscaling_method`| String | Current method: `linear` or `nearest_neighbour`. |
| `ufm_transparency` | String | Active transparency grid (`checks-light`, `checks-dark`, `solid-white`, `solid-black`, `off`). |
| `ufm_loading` | String (`0` or `1`)| `0` if image is loaded, `1` if empty. |
| `ufm_current_index` | String (integer) | 1-based index of current item in playlist (`0` if empty). |
| `ufm_file_count` | String (integer) | Total count of items in playlist. |
| `ufm_width` | String (integer) | Width in pixels of original image (`0` if empty). |
| `ufm_height` | String (integer) | Height in pixels of original image (`0` if empty). |
| `ufm_scale` | String (integer) | Zoom scale as a percentage (`100` = actual size). |
| `ufm_slideshow_duration`| String (float) | Current slideshow interval in seconds. |
| `ufm_slideshow_elapsed` | String (float) | Seconds elapsed since last image cycle. |
