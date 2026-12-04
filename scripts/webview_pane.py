#!/usr/bin/env python3
import subprocess
import sys
import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
gi.require_version("Gdk", "3.0")
from gi.repository import Gtk, WebKit2, Gdk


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


def main() -> int:
    url = sys.argv[1] if len(sys.argv) > 1 else "about:blank"

    win = Gtk.Window(title="NuxCode — Antigravity")
    win.set_default_size(860, 880)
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
    Gtk.main()
    return 0


if __name__ == "__main__":
    sys.exit(main())
