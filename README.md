# <img src="icones/vivaz-64.png" width="40" align="top" alt=""> Vivaz

**English** · [Português](README.pt-BR.md)

Animated and interactive wallpapers for Linux and Windows, written in Rust, in the spirit of Wallpaper Engine.

![Fireflies, one of the bundled examples](evidencias/capturas/vagalumes.png)

> Independent project, not affiliated with Valve or the authors of Wallpaper Engine. This repository contains no Workshop
> wallpapers and no Wallpaper Engine files.

- **Videos and GIFs** through libmpv, with hardware decoding when available
- **GLSL shaders** compatible with the Shadertoy format (`mainImage`), buffers included
- **Appearance** of your choice: six window themes (a retro one among them) and six app icons
- **Layered scenes**: mouse parallax, particles, shaders and a clock
- **Reacts to system sound** (PulseAudio or PipeWire on Linux, WASAPI on Windows)
- **Multiple monitors**, each with its own wallpaper, and playlists that change on a timer
- **Saves resources**: pauses while an app is fullscreen, on battery or when nothing is visible (maximized window, on Windows, X11 and KDE)
- **Steam Workshop**: finds your downloaded items by itself and plays videos, most scenes (`scene.pkg`) and web pages
- **System tray**: next, random or a specific wallpaper, pause and sound, without opening the window (Windows and, on Linux, bars with StatusNotifierItem)
- **English and Portuguese**, following the system language or your choice in *Settings → Language*
- **Visual editor** for scenes with layers, effects, hand-painted masks and adjustable properties

## Where it works

| Environment | Status |
| --- | --- |
| KDE Plasma 6 (Wayland) | Tested with an AMD GPU and one monitor. To keep the desktop icons visible, Vivaz switches the Plasma wallpaper to an empty one while it runs and restores yours on `vivaz quit` |
| Sway | Tested (virtual session, software rendering) |
| X11 with Openbox | Tested (virtual session, software rendering) |
| Hyprland, niri, river, COSMIC | They offer `wlr-layer-shell`; not tested yet |
| Windows 11 | Tested with an AMD GPU and one monitor, web wallpapers included |
| GNOME on Wayland | **Does not work**: GNOME does not implement `wlr-layer-shell` |

On desktops that draw icons, the wallpaper may end up in front of or behind them.
If it does not show up, try the matching option in *Settings → Image*.

## Install

Ready-to-use builds for Windows, Arch/CachyOS and other distributions are in
[Releases](https://github.com/LuckVidal07/Vivaz/releases). To build it yourself:

You need Rust 1.89 or newer and a C compiler. No `-dev` packages are required.

```sh
cargo build --release
install -Dm755 target/release/vivaz ~/.local/bin/vivaz
install -Dm644 vivaz.desktop ~/.local/share/applications/vivaz.desktop
```

On Arch and CachyOS, `ferramentas/pacote-arch.py` builds a package for `pacman -U`, which pulls in the dependencies.

Libraries used at run time:

| For | Debian/Ubuntu | Fedora | Arch |
| --- | --- | --- | --- |
| Videos and sounds | `libmpv2` | `mpv-libs` | `mpv` |
| Web wallpapers | `libwebkit2gtk-4.1-0` and `libgtk-layer-shell0` | `webkit2gtk4.1` and `gtk-layer-shell` | `webkit2gtk-4.1` and `gtk-layer-shell` |
| Reacting to sound | `libpulse0` | `pulseaudio-libs` | `libpulse` |
| The window on X11 | `libxkbcommon-x11-0` | `libxkbcommon-x11` | `libxkbcommon-x11` |

For Windows, build with `cargo build --release --target x86_64-pc-windows-gnu`; for videos and sounds, put `libmpv-2.dll` next to the executable. `WebView2Loader.dll`, produced by the build, has to go along with it too.

To build only the engine and the command line: `cargo build --release --no-default-features`.

## Use

```sh
vivaz                              # graphical interface
vivaz list                         # library
vivaz set aurora                   # on every monitor
vivaz set ~/Videos/sea.mp4 -o DP-1 # on a single one
vivaz prop aurora velocidade=0.5 cor_topo=#ff40a0
vivaz playlist aurora vagalumes --interval 15
vivaz config --fps 30 --render-scale 0.5
vivaz config --language en         # auto, pt or en
vivaz status
```

The bundled wallpapers have Portuguese folder and property names (`velocidade` is speed, `cor_topo` is the top color);
`vivaz prop NAME` lists them. In the window they appear in your language.

`vivaz set` starts the daemon if needed. To start it when you log in, use `vivaz autostart on` or, on compositors
that do not read `~/.config/autostart`:

```
exec vivaz daemon        # Sway
exec-once = vivaz daemon # Hyprland
spawn-at-startup "vivaz" "daemon"  // niri
```

The configuration is in `~/.config/vivaz/config.toml` (run `vivaz reload` after editing it by hand).
If something goes wrong, look at `~/.cache/vivaz/daemon.log` or run `RUST_LOG=vivaz=debug vivaz daemon`.
Log messages are partly in Portuguese.

## Wallpaper Engine wallpapers

Items downloaded by Steam show up in the Library, even while the window is open. *Steam Workshop* opens the search in the
Steam client, where you subscribe to new items; Vivaz does not download anything on its own. If they are in another folder,
use *Add folder…* with the `431960` folder.

The scene format is not documented; compatibility comes from observing installed files and comparing the result with the
original. What works: layers, effects with masks, particles, skeletons, text, scripts, sounds, videos in textures,
parallax, user properties and audio reaction. To test your own items and get a report:

```sh
ferramentas/compatibilidade.sh ~/.local/share/Steam/steamapps/workshop/content/431960 evidencias
```

Subscribing to and downloading Workshop items requires owning Wallpaper Engine on Steam. It does not need to be running.

Some effects use textures and functions from Wallpaper Engine's `assets` folder. It is found automatically if the program
is installed through Steam (via Proton); without it, Vivaz uses its own replacements for the most common ones.

Presets, textures replaced by the user, layers created by scripts and now-playing data also work.
What does not work: *application* items, 3D scenes with models, camera shake and shadows.

Web pages run in a separate process and can only read the wallpaper's own folder, but they do have internet access.

## Create wallpapers

In the **Create** tab, pick a name and add layers from the menu or by dragging files into the window. Drag on the canvas
to move things, use *Paint mask* to limit an effect to an area and *link* to have a field controlled by a property, which
will then appear in the Library. An *adjustment layer* applies effects to everything below it. The result is a regular
folder in `~/.local/share/vivaz/wallpapers` that you can copy to someone else. The rest of this section describes the
format, for those who prefer editing by hand.

Put a folder with a `wallpaper.toml` in `~/.local/share/vivaz/wallpapers`. A single `.mp4`, `.png` or `.glsl` file works
too. The examples in [`wallpapers/`](wallpapers) are a good starting point.

### Shader

```toml
title = "My shader"
type = "shader"
file = "main.glsl"
channels = ["texture.png", "audio", "buffer:0"]   # iChannel0, 1 and 2

[[buffers]]                                       # optional; reads the previous frame
file = "buffer.glsl"
channels = ["buffer:0"]

[properties.speed]                                # becomes `uniform float speed`
type = "float"                                    # float, bool or color
label = "Speed"
default = 1.0
min = 0.0
max = 3.0
```

To offer the texts in Portuguese as well (optional, for any kind of wallpaper):

```toml
[translations.pt]
title = "Meu shader"
description = "..."

[translations.pt.labels]                          # property labels
speed = "Velocidade"
```

You get the Shadertoy uniforms (`iTime`, `iResolution`, `iMouse`, `iDate`...) plus `iAudio` (a texture with the spectrum
at y=0.25 and the waveform at y=0.75), `iBass`, `iMid`, `iTreble` and `iVolume`, from 0 to 1.

### Scene

Layers are drawn in order. Strings like `"$name"` take the value of that property.

```toml
title = "My scene"
type = "scene"

[[layers]]
type = "image"          # image, particles, shader, clock or adjust
file = "background.png"
parallax = 0.3

[[layers]]
type = "particles"
count = 200
color = "#ffffff"
velocity = [0.0, 0.05]  # screen heights per second
size = [0.004, 0.01]
```

Common to all: `parallax`, `opacity`, `blend` (`normal`/`add`), `visible`, `bass_scale`.
Images: `height`, `position`, `color`, `scroll`, `sway`, `bob`, `spin`.
Particles: `sprite`, `area`, `spread`, `turbulence`, `life`, `twinkle`, `stretch`.
Clock: `format`, `font`, `height`, `position`, `color`.

Images and `adjust` layers accept effects. Their names and parameters are in Portuguese:

```toml
[[layers.effects]]
type = "ondas"          # waves; the full list is in src/content/effects.rs
forca = 0.3             # strength
mask = "mask.png"       # optional; white = full effect
```

`vivaz render FOLDER -o test.png --time 5` renders a frame without opening a window, handy while developing.

## Code

`engine.rs` is the main loop; `backend/` creates the surfaces (Wayland, X11 and Windows); `content/` draws each kind of
wallpaper (`content/we/` handles Wallpaper Engine scenes); `gui/` holds the library and the editor; `gfx/` is the OpenGL
layer; `tray/` is the tray icon; `ipc.rs` connects the CLI and the window to the daemon. Interface texts are written in
both languages side by side, with the `tr!` macros from `lang.rs`. Code comments are in Portuguese.

## Resource use

- Scenes and web pages follow the frame rate limit in Settings. On the first run it comes from Wallpaper Engine, if installed; otherwise it is 30. Videos use the frame rate of the file.
- While the wallpaper is covered (maximized or fullscreen window), the screen is locked or the monitor is off, drawing, videos, sound and audio capture all stop.
- Layers that are off-screen or transparent are not processed.
- Anti-aliasing (MSAA) x2, x4 or x8, as in Wallpaper Engine: `vivaz config --msaa 4`. It is only used in scenes with slanted edges or meshes; scenes made with Vivaz's own editor do not use it yet.

Measurements against Wallpaper Engine on a Windows PC are in [`evidencias/benchmark`](evidencias/benchmark/benchmark.md) (in Portuguese).

## License

The Vivaz code is under the [MIT](LICENSE) license. libmpv is not part of this repository; some of its builds are GPL, which
puts obligations on whoever distributes them together. Wallpaper Engine and Steam are trademarks of their owners.
