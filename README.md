# Cyclorama

Cyclorama is an animated wallpaper for Wayland. It makes water flow, lamps flicker and clouds drift in a pixel art picture by changing only its colors. This is called color cycling. It comes with ten wallpapers, and you can make your own from a picture you like.

![A red cabin by a lake at sunset in autumn, with a flowing waterfall, rippling water and smoke from the chimney](examples/preview.gif)

Inspired by Mark Ferrari's color cycling art. The example pictures were made with Nano Banana.

## Why not just use a GIF?

A GIF is a stack of pictures shown one after another, so every extra second makes the file bigger. A Cyclorama wallpaper is one single picture. Each pixel has a number that points to a color in a short list, like paint by numbers. To make the water flow, Cyclorama changes the colors in the list and never touches the numbers. That's what makes it incredibly lightweight: on one screen it uses about 8 to 25 MB of memory depending on settings, and less than 1% of one processor core.

## Install

You need a Wayland desktop that supports layer shell. Cyclorama is tested on Umbriel, niri, Sway, Hyprland and KDE Plasma. It doesn't work on GNOME.

### On Arch Linux and CachyOS

Install it from the AUR, for example with `paru`:

```bash
paru -S cyclorama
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

On NixOS, you can add it to your configuration instead. Add `github:beefsizzle/cyclorama` to the inputs of your flake, and `cyclorama.packages.${pkgs.stdenv.hostPlatform.system}.default` to your packages.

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

## Choose a wallpaper

1. Open the list:

   ```bash
   cyclorama
   ```

   If your terminal can't find the program, use `~/.local/bin/cyclorama` if you downloaded it, or `~/.cargo/bin/cyclorama` if you built it from source.

2. Choose a wallpaper with the arrow keys. The preview shows how it moves.
3. Press Enter to set it.
4. Press `q` to close the list. The wallpaper stays on your screen.

To stop the wallpaper, open the list again and press `s`.

![The list in a terminal. The wallpaper you choose moves in the preview, and Enter puts it on the desktop](examples/list.gif)

The preview is sharp in terminals that can show pictures, such as Ghostty and Kitty. Other terminals show large blocks instead. The wallpaper itself is always sharp.

## Start it with your desktop

Add this command to your compositor's autostart. It brings back your last wallpaper:

```bash
cyclorama run
```

If you downloaded it or built it from source, use the full path here too, such as `~/.local/bin/cyclorama run`.

## Make your own wallpaper

You need a picture and an AI chatbot that can read images. Gemini and ChatGPT have both worked.

Pixel art with water, fire, smoke or lights works best. Only colors change, so a boat or a bird stays where it is. To practice first, use a picture from [`examples/originals`](examples/originals).

1. Open the list and press `n`.
2. Choose your picture and press Enter. You see the ones in the folder you're in and in your Pictures and Downloads folders. To look in another folder, press `f`. You can also drop a picture on the window.
3. Press `g` to copy the picture, and paste it in the chat. It now has a grid, which helps the chatbot find its way around.
4. Press `p` to copy the prompt, which tells the chatbot what to do. Paste it in the same message and send it.
5. Copy the chatbot's whole answer and paste it in Cyclorama, usually with Ctrl+Shift+V. The preview now shows your wallpaper.
6. Press `m` to see which parts move. Each part gets its own color, and the rest turns gray. Press `m` again to go back.
7. Press Enter, type a name and press Enter again to save it.

**To copy the picture,** Cyclorama needs `wl-clipboard`. Without it, upload the file that Cyclorama shows you.

**If the answer has a mistake,** press `c` to copy a message about it. Paste the message in the chat, and paste the new answer in Cyclorama.

**If you want something to look different,** tell the chatbot what, such as "make the smoke slower". Then paste its new answer in Cyclorama.

**To change a wallpaper later,** choose it in the list and press `r`. Follow the same steps, and write what you want to change below the prompt. This works if the wallpaper's original picture and recipe are saved, as they are for the examples and for those you make in the list.

## Change the settings

Choose a wallpaper in the list and press `e`. Change a setting with the left and right arrow keys. If the wallpaper is on your screen, it changes right away. Press `u` to undo all your changes.

| Setting | What it does |
|---|---|
| `scale` | `cover` fills the screen, `contain` shows the whole picture, `integer` keeps every pixel the same size, `stretch` ignores the shape of the picture |
| `background` | The color around the picture in `contain` and `integer` |
| `fps` | Frames per second. A lower number saves power, but the motion is less smooth |
| `blend` | On for smooth color changes, off for steps |
| `crisp` | On for sharper pixels, off for a softer look and less memory |
| Speed of each part | How fast that part moves. 0 keeps it still |

## Where your files are

Your wallpapers are in `~/.local/share/cyclorama`. The examples are added the first time you open the list. If you delete one, it stays away.

A wallpaper is a `.png` picture and a `.toml` file with the same name, which has the settings. The original pictures are in `originals`, and the chatbot's answers are in `recipes`.

The list also shows the wallpapers in the folder you're in and in the folder of your last wallpaper.

## Update

- **AUR:** update it with the rest of your system, for example with `paru`.
- **Nix:** run `nix profile upgrade cyclorama`. If it's in your NixOS configuration, update your flake and rebuild.
- **Download:** do the same steps again with the new file.
- **From source:** run `git pull` and `cargo install --path .` in the `cyclorama` folder you cloned.

Then open the list, press `s` to stop the old version, and press Enter to start your wallpaper in the new one.

## Do it without the list

**Set a wallpaper.** Press Ctrl+C to stop it. To change it, run the command again with another picture:

```bash
cyclorama run picture.png
```

**Use a different wallpaper on each screen.** Run one command for each screen, with the screen's name. If the name is wrong, Cyclorama tells you which screens there are. It doesn't remember these wallpapers. To start them with your desktop, put each command in your autostart, with the full paths of the program and the picture:

```bash
cyclorama run picture.png --output DP-1
```

**Make a wallpaper.** Follow the steps in [`prompts/convert_wallpaper.md`](prompts/convert_wallpaper.md).

**Load settings you changed in a text editor.** If there's a mistake in the file, the list shows where:

```bash
pkill -USR1 cyclorama
```

**Open an older format.** Cyclorama can show Deluxe Paint pictures (`.lbm`, `.bbm`, `.iff`) and CanvasCycle files (`.json`). To change their settings, convert them first:

```bash
cyclorama convert picture.lbm -o wallpaper
```

## Memory, processor and battery

Cyclorama uses about 15 to 25 MB of memory on one screen and 25 to 40 MB on two. It depends on the size of the picture and on your compositor. To use less, turn off `crisp`. It then takes 9 to 12 MB on one screen.

For comparison, the Fall Cabin used 16 MB on one 2560 x 1440 screen. As an 8-second GIF, the same scene used 37 to 125 MB in `awww`, depending on the size of the GIF, and 213 MB in `mpvpaper`.

Cyclorama uses less than 1% of one processor core. Your compositor also has to redraw the screen, and that takes a little more, but only when it's visible. On Umbriel it took 1% of one core on a fast desktop and a little more on an old laptop. 

To save power, choose a lower `fps`. With 10 instead of 20, this cuts the work in half.

On Umbriel, niri and Sway, the wallpaper also rests while a fullscreen window covers it.

## License

[MIT](LICENSE)

## LLM usage

cyclorama is written with the help of an LLM, through a harness. Every change is built, reviewed and tested on an Intel/Nvidia laptop and an all-AMD desktop before it ships.
