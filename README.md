# Music Finder

A small Windows app that listens to whatever is playing on your PC (headphones included) and tells you the song, with one-click YouTube and Spotify links.

- **Auto-search pop-up:** turn on *Pop-up on launch* in Settings and the app opens as a small pop-up at the top right and starts searching by itself.
- **Search speed:** *Fast* (about 3 seconds, shows the song the moment it's found) or *Slow* (about 7 seconds, listens longer for better accuracy).
- **Links:** YouTube opens the exact video when Shazam provides one; Spotify opens in your browser or the Spotify app (a setting).
- Quiet music is boosted automatically before matching.

Built with Rust and [egui](https://github.com/emilk/egui). Audio is captured with WASAPI loopback and matched with [songrec-lib](https://github.com/marin-m/SongRec), which talks to Shazam.

## Build

Needs Rust. The installer also needs [Inno Setup](https://jrsoftware.org/isinfo.php) 6 or 7.

- `build_local.bat` builds `dist\MusicFinder.exe` at the version in `Cargo.toml`.
- `build_installer.bat` also puts `installer\MusicFinder-Setup-<version>.exe` in the `installer` folder.
