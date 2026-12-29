# LijnCtrl for Linux phones

[![Tests](https://github.com/VoidedKN0X/LijnCtrl-Linux/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/VoidedKN0X/LijnCtrl-Linux/actions/workflows/ci.yml) [![Latest release](https://img.shields.io/github/v/release/VoidedKN0X/LijnCtrl-Linux?label=release)](https://github.com/VoidedKN0X/LijnCtrl-Linux/releases/latest) [![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)

A native GTK4/libadwaita version of [LijnCtrl](https://github.com/VoidedKN0X/LijnCtrl), live
[De Lijn](https://www.delijn.be/) bus and tram departures for your stops, for Linux phones
(postmarketOS/Alpine, Phosh). Written in Rust against De Lijn's open data with your own free API key,
with routes from [Transitous](https://transitous.org/) and the Ctrl Tonal look of the Android app.
No Android runtime, no emulation, no web view.

## Screenshots

<p>
  <img src="data/screenshots/1-nearby.png" width="200" alt="Stops near you on the map">
  <img src="data/screenshots/2-departures.png" width="200" alt="Live departures and disruptions at a stop">
  <img src="data/screenshots/3-line.png" width="200" alt="A line with its stops and live vehicles">
</p>

## Features

Everything LijnCtrl for Android does, on a Linux phone:

**Stops tab** with your saved stops and lines; each stop shows its next departures, refreshing live
every 30 seconds while it's on screen, the first one as the Pulse ring. **Live times** from the bus
or tram's position, with how late or early it is, topped up with the timetable so quiet stops and
lines without live data never look empty; cancelled trips are crossed out. **Line badges in De
Lijn's own colours**. **Rename** saved stops ("Home", "Work"), put them in your own order, and
**line filters** so a stop only shows the lines you take.

**Stop pages** with the next 30 departures, the lines that call there, today's disruptions and
diversions, the live feed's service alerts, accessibility, and "copy stop number". **Full
timetable** for any stop, today or the next six days, per hour and per line. **Trip pages**: every
stop of a run with live times while it's on the road, your stop highlighted, the line's disruptions,
**Share** (the departure's text: line, destination, your stop and its time, live or timetable) and
**"Your bus leaves in X minutes" alerts**, 2 to 30 minutes before it leaves your stop: shortly
before, LijnCtrl checks the live time and moves the alert with it, and tells you if the trip is
cancelled. **Line pages**: both directions stop by stop, where the next vehicles are heading, the
line's disruptions, and a map with every vehicle on the line.

**Route planner** from your location, a stop or an address to anywhere, leaving now, at a time or
arriving by a time, planned by Transitous with every Belgian operator, trains included, and live
delays. Each route on a map (which can follow your location), recent routes one tap away, **Go home
/ Go to work** and **Home → Work / Work → Home** in one tap, also in the app icon's menu (long-press
it in the app grid) or as their own icons among your apps (long-press one, *Add to home screen*). Each walk can be handed to a map app (MapsCtrl, GNOME Maps, …) for walking
directions. **Trip guidance**: one notification, kept up to date, tells you what's next and alerts
you when to leave, when your bus or tram is coming and when to get off, with live times.

**Live buses and trams** on the trip map, the route map and the line map, with their line number,
heading and how full they are, moving smoothly between position reports (needs the GTFS Realtime key).
**Leave reminders** for the way to work and back home, on the days and at the time you choose; with
Transitous on they name the first departure. **Disruption alerts** (optional): a notification when De
Lijn reports a new disruption on your saved stops or lines, checked every half hour. **Disruptions on
the departure board**: a departure hit by a disruption or diversion shows a warning you can open for
the full message, in English, Dutch, French or German (your phone's language until you pick one).

**Search** for stops by name (in any word order) or the number on their sign, lines by number, every
stop in a town, and (with Transitous on) shops, addresses and landmarks with the stops around them,
and NMBS/SNCB stations and STIB/MIVB and TEC stops with their **departures from Transitous**, live
where the operator publishes them. **Nearby** stops on an OpenStreetMap map and in a sheet you pull
up, as a list or as one **departures board** of every bus leaving near you; your location comes from
GeoClue, only when you ask.

**Export and import** your saved stops and lines, line filters, Home and Work and settings to a file,
in the Android app's format (never your API keys, PIN or app lock); an import shows what it replaces
and asks first. **Your API keys on more than one device**: in a file of their own, always encrypted with a
password you choose, also from and to the Android app and on the first page of a new install. **Minutes to go or clock times**, always in Belgian time. A tablet layout, and English,
Dutch, French and German.

**Ctrl Tonal look**, as in LijnCtrl for Android: every screen built from deep tones of one colour
family (soft light ones in light mode), cards and settings lists as solid rounded blocks one tone above
the background with icons in small tiles, the next departure inside a glowing ring that fills as it
gets closer, and the floating pill tab bar (see-through in the bar tone over a blur of what scrolls under it; the selected tab on a soft
accent block with its name). Light, dark and pure black follow Phosh's dark-style setting or your
choice. **Colour from wallpaper** (on by default) takes the tones from the phone's accent colour,
otherwise from LijnCtrl's own yellow; **Reduce transparency** makes the tab bar solid. The system fonts only. And a hidden easter egg: a live bus or tram that
is exactly on time gets a little "wow ✨".

**Short vibrations** when you switch tabs, flip a switch or type your PIN; a firmer one when you hold
Home or Work in the route planner and after a wrong PIN. They follow the phone's own feedback setting
(feedbackd): on silent nothing vibrates. The app has no switch of its own for them.

**Privacy and security**: your API keys are encrypted with a key kept in the keyring
(gnome-keyring), and your saved stops, lines, routes, Home and Work and the cached line and
timetable data are encrypted at rest with another keyring key. **App lock** with its own PIN (at
least 6 digits, PBKDF2 with 600,000 rounds and a keyring pepper) and optional fingerprint unlock
through fprintd, wrong-PIN waits that survive restarts, lock again after a chosen time, and "Forgot
PIN?", which erases everything LijnCtrl keeps after asking for the phone's password. While locked, your API keys stay encrypted with the PIN; bus alerts and trip guidance keep a
copy in memory only while they run. LijnCtrl only talks to api.delijn.be, and, once you turn it on,
api.transitous.org; map tiles come from tile.openstreetmap.org. No analytics or tracking.

While a bus alert waits, trip guidance runs, or disruption alerts or a leave reminder are on, LijnCtrl
keeps running when you close its window, and starts at login (`--background`) so alerts survive a
restart.

With [NtfyCtrl](https://github.com/VoidedKN0X/NtfyCtrl-Linux) installed and switched on, LijnCtrl
doesn't stay running for disruption alerts or leave reminders: NtfyCtrl's one small service wakes it
every half hour, and at the time of a reminder (without a window), it checks, notifies and ends again.
It then only stays running while a bus alert or trip guidance is set. Without NtfyCtrl everything
works as described above.

Not possible on Phosh: hiding the app in screenshots and in the app switcher (no such feature exists
for apps there, so those two switches aren't offered), the Android 16 Live Update chip and progress
bar for trip guidance (it is an ordinary notification that's updated), a different notification text
on the lock screen (that's Phosh's own setting), a share
sheet (Phosh has none: Share copies the departure's text, ready to paste), the system's location
permission prompt and settings page (GeoClue and Phosh ask instead; "Open location settings" opens
GNOME Settings), keeping other apps' floating windows off the PIN screen (Wayland already does), and
confirming "Forgot PIN?" with the phone's screen lock (Phosh offers apps no such prompt; LijnCtrl asks
for the phone's password instead). **Colour from wallpaper**: Phosh offers apps no
wallpaper colours (Material You), so LijnCtrl works its tones out from the accent colour chosen in the
phone's settings (libadwaita's system accent) the same way Android does from its own colour. **The ring's glow** is drawn as soft wide strokes,
as GTK has no blur for drawn shapes. **The app icon** is the Android one on its dark tile: a desktop
icon can't switch between the light and dark tile with the theme, and Phosh has no themed (monochrome)
icons.

## Install on your phone (postmarketOS / Alpine, aarch64)

**With apk (recommended).** Add the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk) to the phone once (three commands, in its README), then:

```sh
sudo apk add lijnctrl
```

It installs in `/usr` with everything it needs, and updates with the rest of the system (`sudo apk upgrade`, or GNOME Software's updates).

**Or by hand, from a release:**

Download `LijnCtrl-Linux-<version>-aarch64-alpine.tar.gz` from the
[latest release](https://github.com/VoidedKN0X/LijnCtrl-Linux/releases/latest), then on the phone:

```sh
sudo apk add gtk4.0 libadwaita libshumate gnome-keyring geoclue
tar xzf LijnCtrl-Linux-*-aarch64-alpine.tar.gz && cd LijnCtrl-Linux-*-aarch64-alpine
sh install.sh
```

On postmarketOS with Phosh these packages are normally there already. You need a free De Lijn API
key: make an account on [data.delijn.be](https://data.delijn.be/), subscribe to the free **Open
Data** product, copy your primary key and paste it into LijnCtrl at first start. For live buses and
trams on the maps, also subscribe to the free **GTFS Realtime** product and add that key (at first
start or under Settings).

## Built by GitHub

**Built by GitHub, not on a personal computer.** Releases are built by [GitHub Actions](.github/workflows/ci.yml)
from the code in this repository, natively on aarch64 in Alpine edge, after the tests pass; the job that
builds has no secrets and the job that publishes runs none of the app's code.

**Check a download.** Compare `sha256sum LijnCtrl-Linux-<version>-aarch64-alpine.tar.gz` with the SHA-256 in
the release notes, and check where it was built with the [GitHub CLI](https://cli.github.com/):
`gh attestation verify LijnCtrl-Linux-<version>-aarch64-alpine.tar.gz -R VoidedKN0X/LijnCtrl-Linux --signer-workflow VoidedKN0X/ctrl-apk/.github/workflows/app-release.yml`
(the release workflow is shared by all Ctrl apps and lives in the Ctrl apk repository).

## Privacy

LijnCtrl has no server of its own and no analytics. It only talks to:

- **De Lijn** (api.delijn.be), with your API key
- **Transitous** (api.transitous.org), only once you turn it on, for route planning and address search:
  the start, end and time of a route, and the addresses and places you type
- **OpenStreetMap** (tile.openstreetmap.org), for the map while one is open: it sees which area you look
  at

The links on the You page and the links you tap open in your browser.

## Security

Found a security problem? Please don't open a public issue: [report it privately](https://github.com/VoidedKN0X/LijnCtrl-Linux/security/advisories/new). [SECURITY.md](SECURITY.md) says what counts, which versions get fixes and how releases are built and protected.

## Build

Building from source, the tests and the test hooks: see [DEVELOPMENT.md](DEVELOPMENT.md).

License: GPL-3.0-only, like LijnCtrl. © VKNXWorks. LijnCtrl isn't made or endorsed by De Lijn;
departures, stops and disruptions come from [De Lijn's open data](https://data.delijn.be/). Map data
© [OpenStreetMap](https://www.openstreetmap.org/copyright) contributors.

## Support the project

LijnCtrl is free and open source. If it's useful to you, you can support development on [GitHub Sponsors](https://github.com/sponsors/VoidedKN0X). Bugs and ideas are welcome in the [issue tracker](https://github.com/VoidedKN0X/LijnCtrl-Linux/issues). Starring the repo helps too.

## The Ctrl series

Native apps for self-hosted services and everyday tools, all with the same design. Most of them exist for Android and for Linux phones (postmarketOS / Phosh). The Android apps install from their Releases page or the [CtrlF-Droid](https://github.com/VoidedKN0X/CtrlF-Droid) F-Droid repo, the Linux apps with apk from the [Ctrl apk repository](https://github.com/VoidedKN0X/ctrl-apk).

| App | What it's for | Android | Linux |
| --- | --- | --- | --- |
| AdCtrl | Control your AdGuard Home DNS server | [AdCtrl](https://github.com/VoidedKN0X/AdCtrl) | [AdCtrl-Linux](https://github.com/VoidedKN0X/AdCtrl-Linux) |
| ArrCtrl | Radarr, Sonarr, Prowlarr, Bazarr, qBittorrent, autobrr and Cleanuparr in one app | [ArrCtrl](https://github.com/VoidedKN0X/ArrCtrl) | [ArrCtrl-Linux](https://github.com/VoidedKN0X/ArrCtrl-Linux) |
| AskCtrl | Chat with Claude, OpenAI and your own AI servers, with your own keys | [AskCtrl](https://github.com/VoidedKN0X/AskCtrl) | [AskCtrl-Linux](https://github.com/VoidedKN0X/AskCtrl-Linux) |
| AuthCtrl | Offline two-factor authenticator with an encrypted vault | [AuthCtrl](https://github.com/VoidedKN0X/AuthCtrl) | [AuthCtrl-Linux](https://github.com/VoidedKN0X/AuthCtrl-Linux) |
| BeamCtrl | TV remote for phones with an IR blaster | [BeamCtrl](https://github.com/VoidedKN0X/BeamCtrl) | – |
| BinCtrl | Waste collection calendar for Belgium, with reminders | [BinCtrl](https://github.com/VoidedKN0X/BinCtrl) | [BinCtrl-Linux](https://github.com/VoidedKN0X/BinCtrl-Linux) |
| CallCtrl | Phone app: dialer, call history and in-call screen | [CallCtrl](https://github.com/VoidedKN0X/CallCtrl) | – |
| CameraCtrl | Private camera with RAW (DNG) on every lens | [CameraCtrl](https://github.com/VoidedKN0X/CameraCtrl) | [CameraCtrl-Linux](https://github.com/VoidedKN0X/CameraCtrl-Linux) |
| ChatCtrl | Matrix chat client for matrix.org and self-hosted Synapse | [ChatCtrl](https://github.com/VoidedKN0X/ChatCtrl) | [ChatCtrl-Linux](https://github.com/VoidedKN0X/ChatCtrl-Linux) |
| ClockCtrl | Alarms, timers, stopwatch and world clock | [ClockCtrl](https://github.com/VoidedKN0X/ClockCtrl) | [ClockCtrl-Linux](https://github.com/VoidedKN0X/ClockCtrl-Linux) |
| ContactCtrl | Contacts: browse, edit, import and export | [ContactCtrl](https://github.com/VoidedKN0X/ContactCtrl) | – |
| CordCtrl | Unofficial, native Discord client | [CordCtrl](https://github.com/VoidedKN0X/CordCtrl) | [CordCtrl-Linux](https://github.com/VoidedKN0X/CordCtrl-Linux) |
| CraftyCtrl | Manage Minecraft servers on Crafty Controller | [CraftyCtrl](https://github.com/VoidedKN0X/CraftyCtrl) | [CraftyCtrl-Linux](https://github.com/VoidedKN0X/CraftyCtrl-Linux) |
| DateCtrl | Calendar for the calendars on your phone and your accounts | [DateCtrl](https://github.com/VoidedKN0X/DateCtrl) | [DateCtrl-Linux](https://github.com/VoidedKN0X/DateCtrl-Linux) |
| DiagCtrl | Offline phone tests and reports | [DiagCtrl](https://github.com/VoidedKN0X/DiagCtrl) | – |
| DocCtrl | Private, offline viewer for PDFs, e-books and comics | [DocCtrl](https://github.com/VoidedKN0X/DocCtrl) | [DocCtrl-Linux](https://github.com/VoidedKN0X/DocCtrl-Linux) |
| FilesCtrl | File manager with NFS, SMB, SFTP, FTP and WebDAV | [FilesCtrl](https://github.com/VoidedKN0X/FilesCtrl) | [FilesCtrl-Linux](https://github.com/VoidedKN0X/FilesCtrl-Linux) |
| FluxCtrl | Native Fluxer chat client with voice and video calls | [FluxCtrl](https://github.com/VoidedKN0X/FluxCtrl) | [FluxCtrl-Linux](https://github.com/VoidedKN0X/FluxCtrl-Linux) |
| FrigateCtrl | Watch and review your Frigate NVR cameras | [FrigateCtrl](https://github.com/VoidedKN0X/FrigateCtrl) | [FrigateCtrl-Linux](https://github.com/VoidedKN0X/FrigateCtrl-Linux) |
| GalleryCtrl | Private, offline gallery with an encrypted vault | [GalleryCtrl](https://github.com/VoidedKN0X/GalleryCtrl) | [GalleryCtrl-Linux](https://github.com/VoidedKN0X/GalleryCtrl-Linux) |
| HomeCtrl | Native app for your Home Assistant | [HomeCtrl](https://github.com/VoidedKN0X/HomeCtrl) | [HomeCtrl-Linux](https://github.com/VoidedKN0X/HomeCtrl-Linux) |
| ImmichCtrl | Photos and backup for your Immich server | [ImmichCtrl](https://github.com/VoidedKN0X/ImmichCtrl) | [ImmichCtrl-Linux](https://github.com/VoidedKN0X/ImmichCtrl-Linux) |
| JellyCtrl | Movies, shows, music and Live TV from Jellyfin | [JellyCtrl](https://github.com/VoidedKN0X/JellyCtrl) | [JellyCtrl-Linux](https://github.com/VoidedKN0X/JellyCtrl-Linux) |
| **LijnCtrl** (this app) | Live De Lijn bus and tram departures | [LijnCtrl](https://github.com/VoidedKN0X/LijnCtrl) | [LijnCtrl-Linux](https://github.com/VoidedKN0X/LijnCtrl-Linux) |
| LinkCtrl | Connect your phone and computer (KDE Connect) | [LinkCtrl](https://github.com/VoidedKN0X/LinkCtrl) | [LinkCtrl-Linux](https://github.com/VoidedKN0X/LinkCtrl-Linux) |
| LumenCtrl | Private, offline photo and video editor | [LumenCtrl](https://github.com/VoidedKN0X/LumenCtrl) | [LumenCtrl-Linux](https://github.com/VoidedKN0X/LumenCtrl-Linux) |
| MailCtrl | Email for Gmail and Proton Mail | [MailCtrl](https://github.com/VoidedKN0X/MailCtrl) | [MailCtrl-Linux](https://github.com/VoidedKN0X/MailCtrl-Linux) |
| MapsCtrl | Private, offline maps and navigation | [MapsCtrl](https://github.com/VoidedKN0X/MapsCtrl) | [MapsCtrl-Linux](https://github.com/VoidedKN0X/MapsCtrl-Linux) |
| MemoCtrl | Notes on your Memos server | [MemoCtrl](https://github.com/VoidedKN0X/MemoCtrl) | [MemoCtrl-Linux](https://github.com/VoidedKN0X/MemoCtrl-Linux) |
| NaviCtrl | Music player for Navidrome servers | [NaviCtrl](https://github.com/VoidedKN0X/NaviCtrl) | [NaviCtrl-Linux](https://github.com/VoidedKN0X/NaviCtrl-Linux) |
| NtfyCtrl | Shared ntfy push service for the Ctrl apps, with topics and history | – | [NtfyCtrl-Linux](https://github.com/VoidedKN0X/NtfyCtrl-Linux) |
| PaperCtrl | Scan and browse documents on Paperless-ngx | [PaperCtrl](https://github.com/VoidedKN0X/PaperCtrl) | [PaperCtrl-Linux](https://github.com/VoidedKN0X/PaperCtrl-Linux) |
| PrintCtrl | Bambu Lab printers through Bambuddy, and Spoolman spools | [PrintCtrl](https://github.com/VoidedKN0X/PrintCtrl) | [PrintCtrl-Linux](https://github.com/VoidedKN0X/PrintCtrl-Linux) |
| ProxCtrl | Manage your Proxmox VE server | [ProxCtrl](https://github.com/VoidedKN0X/ProxCtrl) | [ProxCtrl-Linux](https://github.com/VoidedKN0X/ProxCtrl-Linux) |
| RecorderCtrl | Private, offline voice recorder | [RecorderCtrl](https://github.com/VoidedKN0X/RecorderCtrl) | [RecorderCtrl-Linux](https://github.com/VoidedKN0X/RecorderCtrl-Linux) |
| ReelCtrl | Video and music player for the files on your phone and network streams | [ReelCtrl](https://github.com/VoidedKN0X/ReelCtrl) | [ReelCtrl-Linux](https://github.com/VoidedKN0X/ReelCtrl-Linux) |
| RideCtrl | Offline maintenance, fuel and mod log for your vehicles | [RideCtrl](https://github.com/VoidedKN0X/RideCtrl) | [RideCtrl-Linux](https://github.com/VoidedKN0X/RideCtrl-Linux) |
| SeerrCtrl | Request movies and shows on Seerr / Jellyseerr | [SeerrCtrl](https://github.com/VoidedKN0X/SeerrCtrl) | [SeerrCtrl-Linux](https://github.com/VoidedKN0X/SeerrCtrl-Linux) |
| SendCtrl | Send files and text to nearby devices with LocalSend | [SendCtrl](https://github.com/VoidedKN0X/SendCtrl) | [SendCtrl-Linux](https://github.com/VoidedKN0X/SendCtrl-Linux) |
| ShutterCtrl | Remote control and photo transfer for Canon cameras | [ShutterCtrl](https://github.com/VoidedKN0X/ShutterCtrl) | – |
| SkyCtrl | Weather, air quality, pollen and warnings for your places | [SkyCtrl](https://github.com/VoidedKN0X/SkyCtrl) | [SkyCtrl-Linux](https://github.com/VoidedKN0X/SkyCtrl-Linux) |
| SoundCtrl | JBL headphones and speakers, without the account | [SoundCtrl](https://github.com/VoidedKN0X/SoundCtrl) | – |
| SumCtrl | Offline calculator, unit converter and work tools | [SumCtrl](https://github.com/VoidedKN0X/SumCtrl) | [SumCtrl-Linux](https://github.com/VoidedKN0X/SumCtrl-Linux) |
| SynapseCtrl | Administer your Matrix Synapse server | [SynapseCtrl](https://github.com/VoidedKN0X/SynapseCtrl) | [SynapseCtrl-Linux](https://github.com/VoidedKN0X/SynapseCtrl-Linux) |
| TalkCtrl | Cardo intercom settings, radio and updates | [TalkCtrl](https://github.com/VoidedKN0X/TalkCtrl) | – |
| TapoCtrl | Tapo plugs, bulbs and cameras on your home network | [TapoCtrl](https://github.com/VoidedKN0X/TapoCtrl) | [TapoCtrl-Linux](https://github.com/VoidedKN0X/TapoCtrl-Linux) |
| TextCtrl | Private SMS and MMS messaging | [TextCtrl](https://github.com/VoidedKN0X/TextCtrl) | – |
| TrueCtrl | Monitor and manage your TrueNAS server | [TrueCtrl](https://github.com/VoidedKN0X/TrueCtrl) | [TrueCtrl-Linux](https://github.com/VoidedKN0X/TrueCtrl-Linux) |
| TubeCtrl | YouTube without ads, with SponsorBlock, Return YouTube Dislike and DeArrow | [TubeCtrl](https://github.com/VoidedKN0X/TubeCtrl) | [TubeCtrl-Linux](https://github.com/VoidedKN0X/TubeCtrl-Linux) |
| VaultCtrl | Bitwarden and Vaultwarden password manager | [VaultCtrl](https://github.com/VoidedKN0X/VaultCtrl) | [VaultCtrl-Linux](https://github.com/VoidedKN0X/VaultCtrl-Linux) |
| WakeCtrl | Keep the screen awake, per app or while charging | [WakeCtrl](https://github.com/VoidedKN0X/WakeCtrl) | – |
| WrtCtrl | Manage your OpenWrt router | [WrtCtrl](https://github.com/VoidedKN0X/WrtCtrl) | [WrtCtrl-Linux](https://github.com/VoidedKN0X/WrtCtrl-Linux) |

## License

LijnCtrl for Linux is free software under the GNU General Public License v3 (GPL-3.0-only). See [LICENSE](LICENSE).
