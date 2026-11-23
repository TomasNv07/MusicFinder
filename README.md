# Music Finder

Hear a song and want to know what it is? Music Finder listens to whatever is playing on your PC, headphones included, tells you the song, and gives you one-click links to YouTube and Spotify.

[![Latest release](https://img.shields.io/github/v/release/TomasNv07/MusicFinder?label=download&color=6679d8)](https://github.com/TomasNv07/MusicFinder/releases/latest)
[![License: GPL v3](https://img.shields.io/badge/license-GPL--3.0-blue.svg)](LICENSE)
![Platform: Windows](https://img.shields.io/badge/platform-Windows%2010%2F11-lightgrey)

<p align="center">
  <img src="assets/screenshots/popup.png" alt="Music Finder pop-up showing a recognised song" height="260">
  &nbsp;&nbsp;
  <img src="assets/screenshots/settings.png" alt="Music Finder settings" height="260">
</p>

## Download

Get the installer from the **[latest release](https://github.com/TomasNv07/MusicFinder/releases/latest)** (`MusicFinder-Setup-<version>.exe`). It installs for your user only, no admin rights needed.

## Features

- **Listens to your output, not your microphone.** It hears what's playing through your current speakers or headphones, whatever app it comes from.
- **Pop-up mode.** Turn on *Pop-up on launch* and the app opens as a small pop-up at the top right and starts searching by itself.
- **Fast or Slow.** *Fast* finds most songs in around 3 seconds and shows the result the moment it's found. *Slow* listens for around 7 seconds for better accuracy.
- **Works with quiet music.** The audio is boosted automatically before matching.
- **YouTube and Spotify links.** YouTube opens the exact video when one is available. Spotify opens in your browser or in the Spotify app, your choice.
- **Small and fast.** A single native executable of about 6 MB, written in Rust.

## Build from source

You need [Rust](https://rustup.rs/) on Windows. The installer also needs [Inno Setup](https://jrsoftware.org/isinfo.php) 6 or 7.

```powershell
# run it
cargo run --release

# build dist\MusicFinder.exe
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -ExeOnly

# build dist\MusicFinder.exe and the installer in installer\
powershell -ExecutionPolicy Bypass -File scripts\build-release.ps1 -InstallerDir installer
```

The version comes from `Cargo.toml`.

## How it works

1. The system audio is captured with WASAPI loopback ([cpal](https://github.com/RustAudio/cpal)).
2. A rolling window of that audio is turned into a fingerprint and sent to Shazam using [songrec-lib](https://github.com/marin-m/SongRec).
3. The window is [egui](https://github.com/emilk/egui) with a custom title bar.

Music Finder uses Shazam's unofficial, undocumented API through songrec-lib. It is not affiliated with or endorsed by Shazam or Apple, and the API can change or stop working at any time.

## Contributing

Issues and pull requests are welcome.

## License

[GPL-3.0-or-later](LICENSE). Music Finder includes [SongRec](https://github.com/marin-m/SongRec)'s library, which is GPL-3.0.
