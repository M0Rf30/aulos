# Installation

See also [platform support](platform-support.md) and [Android](android.md). Back to the [documentation index](../README.md).

## Arch Linux (AUR)

```bash
paru -S aulos-bin   # prebuilt release
paru -S aulos-git   # build from the latest commit
```

## Flatpak

Every release has a Flatpak bundle for x86_64 and aarch64 (`aulos-<version>-<arch>.flatpak`, with a `.sha256` file), and the Flatpak repository updates through `flatpak update`:

```bash
flatpak install --user https://m0rf30.github.io/flatpak/io.github.m0rf30.aulos.flatpakref
flatpak run io.github.m0rf30.aulos
```

The sandbox gives Aulos read and write access to `~/Music` only (the tag editor and the converter write there); other folders and single files come through the file chooser. It ships its own `ffmpeg`, so the converter's MP3, AAC, Ogg Vorbis and ALAC output works without anything installed on the host. The tag editor and the converter can write only inside the folders the sandbox shares; grant another folder with `flatpak override --user --filesystem=/path/to/music io.github.m0rf30.aulos`.

## Prebuilt binaries

Each [GitHub release](https://github.com/M0Rf30/aulos/releases) ships `aulos-<version>-x86_64-unknown-linux-gnu.tar.gz` and `aulos-<version>-aarch64-unknown-linux-gnu.tar.gz`, each with a `.sha256` checksum. Release binaries include the visualizer.

```bash
sha256sum -c aulos-<version>-<target>.tar.gz.sha256
tar xzf aulos-<version>-<target>.tar.gz
cd aulos-<version>-<target>
sudo just install
```

The archive contains the `aulos` binary, the `justfile`, `resources/` (desktop entry, AppStream metainfo, icon), `LICENSE` and `README.md`. Without [just](https://github.com/casey/just), copy those into `/usr/bin` and `/usr/share` by hand.

**Runtime requirements:**
- A Wayland or X11 desktop, with a Vulkan or GL driver.
- ALSA (`alsa-lib`).
- `libpipewire-0.3` (the binary links it, also when you never use the visualizer's MPD capture) and a Vulkan or GL driver.
- Optional: `ffmpeg`, for MP3, AAC, Ogg Vorbis and ALAC output in the converter (FLAC, WAV, AIFF and Opus need nothing).
- Optional: MilkDrop (`.milk` / `.milk2`) presets.

### Windows

`aulos-<version>-x86_64-pc-windows-msvc-setup.exe` installs Aulos for your user (no administrator rights needed; the wizard also offers an all-users install), adds a Start menu entry and an uninstaller. Without an installer, `aulos-<version>-x86_64-pc-windows-msvc.zip` holds `aulos.exe`, `LICENSE` and `README.md`: unzip it and run it. The files are signed when the release was built with a code-signing certificate; otherwise Windows SmartScreen may warn about an unknown publisher.

### macOS

`aulos-<version>-x86_64-apple-darwin.dmg` (Intel) contains `Aulos.app`: drag it to Applications. There is no Apple silicon build at the moment: [build from source](#macos-1) on those Macs, or run the Intel one through Rosetta 2. The same app is also in a `.zip`, and a bare binary in a `.tar.gz`. The app is signed ad hoc but not notarized, so on the first launch right-click it and choose Open (or run `xattr -dr com.apple.quarantine /Applications/Aulos.app` once). `Aulos.app` shows up under Finder's "Open With" for audio files.

Each file has a `.sha256` file next to it.

## From source

You need a Rust toolchain of version 1.100 or newer (edition 2024); the repository's `rust-toolchain.toml` selects the current stable one with rustfmt and clippy.

### Linux

You also need `just` and the development packages for xkbcommon, Wayland, ALSA and PipeWire (the visualizer is part of every desktop build). On Debian or Ubuntu:

```bash
sudo apt install pkg-config libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libxcb-randr0-dev libxcb-xinput-dev libegl1-mesa-dev \
  libgles2-mesa-dev libglib2.0-dev libfontconfig-dev libasound2-dev libpipewire-0.3-dev libspa-0.2-dev
git clone https://github.com/M0Rf30/aulos
cd aulos
just build-release
sudo just install
```

`bindgen` (pipewire-sys) also needs `libclang`. For the converter's MP3, AAC, Ogg Vorbis and ALAC output, install `ffmpeg`.

### Windows

Install [rustup](https://rustup.rs) with the MSVC toolchain (Visual Studio Build Tools, "Desktop development with C++"), then:

```powershell
git clone https://github.com/M0Rf30/aulos
cd aulos
cargo build --release
```

The binary is `target\release\aulos.exe`.

### macOS

Install the Xcode command line tools and a Rust toolchain, then:

```bash
xcode-select --install
git clone https://github.com/M0Rf30/aulos
cd aulos
cargo build --release
```

The binary is `target/release/aulos`. To build an `.app` bundle, install [cargo-bundle](https://github.com/burtonageo/cargo-bundle) and run it from the repository root (the bundle metadata is in `crates/aulos/Cargo.toml`):

```bash
cargo install cargo-bundle
cargo bundle --release -p aulos
```

The repository layout is described in [code layout](../development/architecture.md).
