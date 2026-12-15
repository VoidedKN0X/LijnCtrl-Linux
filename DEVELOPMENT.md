# LijnCtrl for Linux phones: development

## Build

```sh
scripts/make-sysroot.sh                            # once: the phone's libraries (Alpine aarch64)
scripts/build-phone.sh --release                   # cross-build for the phone (with the maps)
PHONE=user@172.16.42.1 scripts/install-phone.sh    # build and install into the phone's ~/.local
scripts/make-release.sh                            # the release tarball
cargo run                                          # run on this computer (add --features maps with libshumate installed)
```

For checking screens on a device without a De Lijn key, `scripts/mock-delijn.py` is a small stand-in
for De Lijn's API (a made-up network of three lines in Gent with live times, disruptions and live
vehicles); start LijnCtrl with `LIJNCTRL_TEST_BASE=http://127.0.0.1:8080` and the key
`test-key-123` (GTFS key `test-gtfs-456`). Other hooks: `LIJNCTRL_TAB=plan`,
`LIJNCTRL_PAGE=settings` (or `you`, `stop/2/200553`, `line/2/4`, `trip/…`, `go/HOME`, several
separated by commas), `LIJNCTRL_IMPORT=export.json`, `LIJNCTRL_SEARCH=gent`,
`LIJNCTRL_FAKE_LOCATION=51.05,3.72`, `LIJNCTRL_TEST_KEY=…` (and `LIJNCTRL_TEST_GTFS_KEY=…`),
`LIJNCTRL_SHOW_MAP=1`, `LIJNCTRL_NEARBY_BOARD=1`, `LIJNCTRL_TEST_ALERT=2` (on a trip page),
`LIJNCTRL_TEST_GUIDE=1` (on a route page) and `LIJNCTRL_CHECK_DISRUPTIONS=1`. `LIJNCTRL_TEST=1` runs a
separate test instance (app id `com.vknxworks.LijnCtrl.Test`, its own keyring items and D-Bus name);
use it with temporary `XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_CACHE_HOME`. There, `LIJNCTRL_TEST_FRAMES=12` scrolls
the visible tab for 4 s after 12 s and prints the frame times (`CTRL_BLUR=0` turns the tab bar's blur
off, `CTRL_BLUR_RADIUS=20` sets its radius).

## Test builds

Everything above that reads `LIJNCTRL_…` or `CTRL_BLUR…` variables (test instances, opening
screens, the frame test, filling in forms) only exists in builds with the `testhooks` cargo feature, which
is off by default and never used by `scripts/make-release.sh`:

```sh
scripts/build-phone.sh --release --features testhooks
cargo test --features testhooks
```

Release builds contain none of it (`strings lijnctrl | grep -i LIJNCTRL_` finds nothing).

### Long runs and large text (test builds)

`LIJNCTRL_TEST_SOAK=5` goes back to the first screen and opens the next screen every 5 s, round and round
(`LIJNCTRL_TEST_SOAK_ONLY=a,b` only those steps; `blank` is a plain page to compare with), to watch memory,
threads and file descriptors over 10 minutes. `LIJNCTRL_TEST_FONT=1.25` or `CTRL_FONT_SCALE=1.25` scales text
like the system's text size and prints `TEST overflow` lines for anything wider than the window.
`CTRL_TEST_RELEASE=1` reports whether closed screens are freed (release.rs; `=0` keeps their handlers).
`CTRL_BLUR_TRACK=0` makes the bar blur again on every change (blurbar.rs v5 trackers off).
Run these in a private headless phoc (WLR_BACKENDS=headless, temp HOME/XDG, private D-Bus, throwaway keyring).

## Releases

Releases are built by GitHub Actions, not on the PC (`.github/workflows/ci.yml`): bump `version` in
`Cargo.toml`, write the release note as the commit message's body, push to main. The tests run first;
then `scripts/make-release.sh` builds the tarball natively on aarch64 in Alpine edge, and the release is
published with the tarball, its SHA-256 and a build attestation.
