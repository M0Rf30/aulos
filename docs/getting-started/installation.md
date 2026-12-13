# Installation

See also [platform support](platform-support.md) and [Android](android.md). Back to the [documentation index](../README.md).

## Arch Linux (AUR)

```bash
paru -S aulos-bin   # prebuilt release
paru -S aulos-git   # build from the latest commit
```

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
- `libpipewire-0.3` and a Vulkan or GL driver, for the visualizer.
- Optional: `ffmpeg`, for MP3, AAC, Ogg Vorbis and ALAC output in the converter (FLAC, WAV, AIFF and Opus need nothing).
- Optional: MilkDrop (`.milk` / `.milk2`) presets.

Windows releases are a `.zip` (`aulos.exe`, `LICENSE`, `README.md`) and macOS releases a `.tar.gz` per architecture (`aarch64-apple-darwin`, `x86_64-apple-darwin`) with the `aulos` binary, `LICENSE` and `README.md`; each has a `.sha256` file next to it. Unzip or untar and run it. The macOS binary is not code-signed, so Gatekeeper may ask you to allow it.

## From source

You need a recent stable Rust toolchain (edition 2024).

### Linux

You also need `just` and the development packages for xkbcommon, Wayland and ALSA. On Debian or Ubuntu:

```bash
sudo apt install pkg-config libxkbcommon-dev libwayland-dev libasound2-dev
git clone https://github.com/M0Rf30/aulos
cd aulos
just build-release
sudo just install
```

To build with the visualizer, as the release binaries are, also install `libpipewire-0.3-dev libspa-0.2-dev`, then run:

```bash
just build-release --features visualizer
```

### Windows

Install [rustup](https://rustup.rs) with the MSVC toolchain (Visual Studio Build Tools, "Desktop development with C++"), then:

```powershell
git clone https://github.com/M0Rf30/aulos
cd aulos
cargo build --release --features visualizer
```

The binary is `target\release\aulos.exe`.

### macOS

Install the Xcode command line tools and a Rust toolchain, then:

```bash
xcode-select --install
git clone https://github.com/M0Rf30/aulos
cd aulos
cargo build --release --features visualizer
```

The binary is `target/release/aulos`. To build an `.app` bundle, install [cargo-bundle](https://github.com/burtonageo/cargo-bundle) and run it from the repository root (the bundle metadata is in `crates/aulos/Cargo.toml`):

```bash
cargo install cargo-bundle
cargo bundle --release -p aulos
```

The repository layout is described in [code layout](../development/architecture.md).
