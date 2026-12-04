#!/home/kuro/.local/share/macstudio-agents/venv/bin/python
import argparse
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

sys.stdout.reconfigure(line_buffering=True)


def find_cached_xip(cache_dir: Path) -> Path | None:
    if not cache_dir.exists():
        return None
    candidates = []
    for p in cache_dir.iterdir():
        if p.is_file() and p.name.startswith("Xcode") and p.name.endswith(".xip"):
            # Skip partial or incomplete archives (< 1 GB)
            if p.stat().st_size > 1_000_000_000:
                part = cache_dir / f"{p.name}.crdownload"
                part2 = cache_dir / f"{p.name}.part"
                if not part.exists() and not part2.exists():
                    candidates.append(p)
    if not candidates:
        return None
    candidates.sort(key=lambda x: x.stat().st_mtime, reverse=True)
    return candidates[0]


def run_xtool_sdk_install(xip_path: Path) -> int:
    print(f"[MacStudio] Running: xtool sdk install {xip_path}")
    proc = subprocess.Popen(
        ["xtool", "sdk", "install", str(xip_path)],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        bufsize=1,
    )
    assert proc.stdout is not None
    for line in proc.stdout:
        print(line.rstrip("\n"))
    return proc.wait()


def pick_xcode_download_link(page):
    links = page.locator("a[href*='.xip']")
    count = links.count()
    if count == 0:
        return None, None
    best_idx = None
    best_href = None
    for i in range(count):
        href = links.nth(i).get_attribute("href") or ""
        text = (links.nth(i).inner_text() or "").lower()
        lower = href.lower()
        if "xcode" not in lower:
            continue
        if "beta" in lower or "release_candidate" in lower or "beta" in text:
            if best_idx is None:
                best_idx = i
                best_href = href
            continue
        if "xcode_16" in lower or "xcode%2016" in lower:
            return links.nth(i), href
        if best_idx is None:
            best_idx = i
            best_href = href
    if best_idx is not None:
        return links.nth(best_idx), best_href
    return None, None


def main() -> int:
    parser = argparse.ArgumentParser(description="Auto-download Xcode.xip via Apple Developer and install Darwin SDK")
    parser.add_argument("--cache-dir", default=os.path.expanduser("~/.xtool/cache"))
    args = parser.parse_args()

    cache_dir = Path(os.path.expanduser(args.cache_dir))
    cache_dir.mkdir(parents=True, exist_ok=True)
    print(f"[MacStudio] Darwin SDK cache directory: {cache_dir}")

    cached = find_cached_xip(cache_dir)
    if cached is not None:
        print(f"[MacStudio] Found cached Xcode archive: {cached}")
        return run_xtool_sdk_install(cached)

    profile_dir = Path(os.path.expanduser("~/.local/share/macstudio-agents/apple-dev-profile"))
    profile_dir.mkdir(parents=True, exist_ok=True)

    url = "https://developer.apple.com/download/all/?q=Xcode"
    print(f"[MacStudio] Launching Chromium (Playwright) -> {url}")

    with sync_playwright() as p:
        context = p.chromium.launch_persistent_context(
            user_data_dir=str(profile_dir),
            headless=False,
            accept_downloads=True,
            downloads_path=str(cache_dir),
            viewport={"width": 1280, "height": 860},
        )
        page = context.pages[0] if context.pages else context.new_page()
        page.goto(url, wait_until="domcontentloaded", timeout=60000)

        login_notified = False
        target_link = None
        target_href = None
        deadline = time.time() + 600  # 10 minutes for user Apple ID / 2FA sign-in

        while time.time() < deadline:
            current_url = page.url.lower()
            if "idmsa.apple.com" in current_url or "signin" in current_url:
                if not login_notified:
                    print("[MacStudio] Please complete Apple ID / 2FA sign-in in the Chromium window...")
                    login_notified = True
                time.sleep(2)
                continue

            target_link, target_href = pick_xcode_download_link(page)
            if target_link is not None:
                break

            if not login_notified:
                print("[MacStudio] Waiting for Apple Developer Downloads list (sign in if prompted)...")
                login_notified = True
            time.sleep(2)

        if target_link is None:
            print("[MacStudio] Timed out waiting for Xcode .xip download link on developer.apple.com.")
            context.close()
            return 1

        print(f"[MacStudio] Found Xcode archive link: {target_href}")
        print("[MacStudio] Starting Xcode.xip download...")

        stop_event = threading.Event()
        start_ts = time.time()

        def monitor_progress():
            while not stop_event.is_set():
                total_bytes = 0
                for f in cache_dir.iterdir():
                    if f.is_file() and (".xip" in f.name or ".crdownload" in f.name):
                        try:
                            total_bytes = max(total_bytes, f.stat().st_size)
                        except OSError:
                            pass
                mb = total_bytes / (1024 * 1024)
                elapsed = int(time.time() - start_ts)
                print(f"[MacStudio] Downloading Xcode.xip... {mb:.1f} MB ({elapsed}s elapsed)")
                stop_event.wait(2.0)

        mon = threading.Thread(target=monitor_progress, daemon=True)
        mon.start()

        try:
            with page.expect_download(timeout=0) as dl_info:
                target_link.click()
            download = dl_info.value
            filename = download.suggested_filename or "Xcode.xip"
            dest = cache_dir / filename
            download.save_as(str(dest))
        finally:
            stop_event.set()
            mon.join(timeout=2.0)

        print(f"[MacStudio] Download complete: {dest}")
        context.close()

    return run_xtool_sdk_install(dest)


if __name__ == "__main__":
    sys.exit(main())
