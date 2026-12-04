#!/usr/bin/env python3
import json
import os
import signal
import subprocess
import sys
import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
gi.require_version("Gdk", "3.0")
from gi.repository import Gtk, WebKit2, Gdk, GLib

DOCK_PID_FILE = "/tmp/nuxcode_ag_dock.pid"
DOCK_CONF_FILE = "/tmp/nuxcode_ag_dock.json"


def is_external_url(uri: str) -> bool:
    if not uri:
        return False
    if not (uri.startswith("http://") or uri.startswith("https://")):
        return False
    return not (
        uri.startswith("http://127.0.0.1")
        or uri.startswith("http://localhost")
        or uri.startswith("https://127.0.0.1")
        or uri.startswith("https://localhost")
    )


def open_external(uri: str) -> None:
    try:
        subprocess.Popen(["xdg-open", uri], start_new_session=True)
    except Exception:
        pass


def replace_existing_dock_pid() -> None:
    if os.path.exists(DOCK_PID_FILE):
        try:
            with open(DOCK_PID_FILE, "r", encoding="utf-8") as f:
                old_pid = int(f.read().strip())
            if old_pid != os.getpid():
                os.kill(old_pid, signal.SIGTERM)
        except Exception:
            pass
    try:
        with open(DOCK_PID_FILE, "w", encoding="utf-8") as f:
            f.write(str(os.getpid()))
    except Exception:
        pass


def main() -> int:
    args = sys.argv[1:]
    url = args[0] if len(args) >= 1 else "about:blank"
    dock_mode = "--dock" in args
    default_ai_w = 320
    default_ag_h = 340
    if dock_mode:
        idx = args.index("--dock")
        if idx + 1 < len(args):
            try:
                default_ai_w = int(float(args[idx + 1]))
            except ValueError:
                pass
        if idx + 2 < len(args):
            try:
                default_ag_h = int(float(args[idx + 2]))
            except ValueError:
                pass
        replace_existing_dock_pid()

    title = "nuxcode-antigravity-dock" if dock_mode else "NuxCode — Antigravity"
    win = Gtk.Window(title=title)
    win.set_default_size(
        max(210, default_ai_w - 24) if dock_mode else 860,
        max(160, default_ag_h - 44) if dock_mode else 880,
    )
    if dock_mode:
        win.set_decorated(False)
        win.set_skip_taskbar_hint(True)
        win.set_skip_pager_hint(True)
        win.set_keep_above(True)

    win.connect("destroy", Gtk.main_quit)

    bg = Gdk.RGBA()
    bg.parse("#0F172A")

    webview = WebKit2.WebView()
    webview.set_background_color(bg)

    settings = webview.get_settings()
    settings.set_enable_javascript(True)
    settings.set_enable_html5_local_storage(True)
    settings.set_enable_html5_database(True)
    settings.set_enable_developer_extras(True)
    settings.set_javascript_can_access_clipboard(True)
    settings.set_allow_universal_access_from_file_urls(True)
    settings.set_allow_file_access_from_file_urls(True)
    settings.set_javascript_can_open_windows_automatically(True)

    def on_decide_policy(wv, decision, decision_type):
        if decision_type in (
            WebKit2.PolicyDecisionType.NAVIGATION_ACTION,
            WebKit2.PolicyDecisionType.NEW_WINDOW_ACTION,
        ):
            nav = decision.get_navigation_action()
            req = nav.get_request() if nav else None
            uri = req.get_uri() if req else ""
            if is_external_url(uri):
                open_external(uri)
                decision.ignore()
                return True
        return False

    def on_create(wv, navigation_action):
        req = navigation_action.get_request() if navigation_action else None
        uri = req.get_uri() if req else ""
        if is_external_url(uri):
            open_external(uri)
        return None

    webview.connect("decide-policy", on_decide_policy)
    webview.connect("create", on_create)

    win.add(webview)
    win.show_all()
    webview.load_uri(url)

    if dock_mode:
        last_geom = {"rect": None}

        def sync_dock_geometry():
            try:
                ai_w = default_ai_w
                ag_h = default_ag_h
                visible = True
                if os.path.exists(DOCK_CONF_FILE):
                    with open(DOCK_CONF_FILE, "r", encoding="utf-8") as f:
                        conf = json.load(f)
                    ai_w = int(conf.get("ai_width", ai_w))
                    ag_h = int(conf.get("ag_height", ag_h))
                    visible = bool(conf.get("visible", True))

                out = subprocess.check_output(["hyprctl", "clients", "-j"], text=True)
                clients = json.loads(out)

                nux = None
                dock = None
                for c in clients:
                    cls = str(c.get("class", "")).lower()
                    ttl = str(c.get("title", ""))
                    if ttl == "nuxcode-antigravity-dock":
                        dock = c
                    elif cls == "macstudio" or ttl == "NuxCode":
                        nux = c

                if nux is None:
                    Gtk.main_quit()
                    return False

                if not visible:
                    if win.get_visible():
                        win.hide()
                    return True
                elif not win.get_visible():
                    win.show_all()

                if dock is None:
                    return True

                nx, ny = nux.get("at", [0, 0])
                nw, _nh = nux.get("size", [1360, 840])
                dock_w = max(210, ai_w - 24)
                dock_x = int(nx + nw - ai_w + 12)
                dock_y = int(ny + 108)
                dock_h = max(160, ag_h - 44)
                rect = (dock_x, dock_y, dock_w, dock_h)

                if last_geom["rect"] != rect:
                    addr = dock.get("address", "")
                    if addr:
                        batch = (
                            f"dispatch setfloating address:{addr}; "
                            f"dispatch setprop address:{addr} noborder 1; "
                            f"dispatch movewindowpixel exact {dock_x} {dock_y},address:{addr}; "
                            f"dispatch resizewindowpixel exact {dock_w} {dock_h},address:{addr}"
                        )
                        subprocess.run(
                            ["hyprctl", "--batch", batch],
                            stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL,
                        )
                        last_geom["rect"] = rect
            except Exception:
                pass
            return True

        GLib.timeout_add(150, sync_dock_geometry)

    Gtk.main()
    return 0


if __name__ == "__main__":
    sys.exit(main())
