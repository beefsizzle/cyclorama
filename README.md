# Cyclorama

Cyclorama is an ultralight animated wallpaper for Wayland, with a TUI (a list in your terminal) to choose from. It makes water flow, lamps flicker and clouds drift in a pixel art picture by changing only its colors. This is called color cycling. It comes with ten wallpapers, and you can make your own from a picture you like.

![A red cabin by a lake at sunset in autumn, with a flowing waterfall, rippling water and smoke from the chimney](examples/preview.gif)

Inspired by Mark Ferrari's color cycling art. The example pictures were made with Nano Banana.

## Why not just use a GIF?

A GIF stores a whole stack of pictures. A Cyclorama wallpaper is one single picture. Each pixel has a number that points to a color in a short list, like paint by numbers. To make the water flow, Cyclorama changes the colors in the list and never touches the numbers. That's what makes it incredibly lightweight compared to a GIF. On one screen it uses about 8 to 16 MB of memory depending on settings, or up to 25 MB on some compositors, and less than 1% of one processor core.

## Install

You need a Wayland desktop that supports layer shell. Cyclorama is tested on Umbriel, niri, Sway, Hyprland and KDE Plasma. It doesn't work on GNOME.

### On Arch-based distributions

Install it from the AUR, for example with `yay`:

```bash
yay -S cyclorama
```

### With Nix

If you use Nix with flakes, this tries Cyclorama without installing it:

```bash
nix run github:beefsizzle/cyclorama
```

This installs it:

```bash
nix profile add github:beefsizzle/cyclorama
```

On NixOS, you can also [add it to your configuration](docs/guide.md#add-it-to-your-nixos-configuration).

### On other distributions

1. Download the `.tar.gz` file from the [latest release](https://github.com/beefsizzle/cyclorama/releases/latest). It's for computers with an Intel or AMD processor.
2. Run these commands in the folder you downloaded it to:

   ```bash
   tar -xzf cyclorama-*-x86_64-linux.tar.gz
   install -D cyclorama-*-x86_64-linux/cyclorama ~/.local/bin/cyclorama
   ```

### From source

You need [Rust](https://rustup.rs). Run these commands:

```bash
git clone https://github.com/beefsizzle/cyclorama.git
cd cyclorama
cargo install --path .
```

## Get started

1. Open the list of wallpapers in the TUI:

   ```bash
   cyclorama
   ```

   If your terminal can't find the program, use `~/.local/bin/cyclorama` if you downloaded it, or `~/.cargo/bin/cyclorama` if you built it from source.

2. Choose a wallpaper with the arrow keys and press Enter to set it.
3. Press `q` to close the list. The wallpaper stays on your screen.

![The list in a terminal. The wallpaper you choose moves in the preview, and Enter puts it on the desktop](examples/list.gif)

To get your wallpaper back every time you log in, add `cyclorama run` to your compositor's autostart. If you downloaded it or built it from source, use the full path there too, such as `~/.local/bin/cyclorama run`.

## Learn more

The [guide](docs/guide.md) explains the rest:

- [Make your own wallpaper](docs/guide.md#make-your-own-wallpaper) from a picture, with help from an AI chatbot
- [Change the settings](docs/guide.md#change-the-settings), such as speed and sharpness
- [Update Cyclorama](docs/guide.md#update)
- [Use it without the list](docs/guide.md#do-it-without-the-list), for example with a different wallpaper on each screen
- [Memory, processor and battery](docs/guide.md#memory-processor-and-battery)

## License

[MIT](LICENSE)

## LLM usage

cyclorama is written with the help of an LLM, through a harness. Every change is built, reviewed and tested on an Intel/Nvidia laptop and an all-AMD desktop before it ships.
