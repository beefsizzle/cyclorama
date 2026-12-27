# Cyclorama

Cyclorama is an animated wallpaper for Wayland. It makes water flow, lamps flicker and clouds drift in a pixel art picture by changing only its colors. This is called color cycling. You can use your own pictures, too.

![A red cabin by a lake at sunset in autumn, with a flowing waterfall, rippling water and smoke from the chimney](examples/preview.gif)

Inspired by Mark Ferrari's color cycling art. The example pictures were made with Nano Banana.

## Why not just use a GIF?

A GIF is a stack of pictures shown one after another, so every extra second makes the file bigger. A Cyclorama wallpaper is one single picture. Each pixel has a number that points to a color in a short list, like paint by numbers. To make the water flow, Cyclorama changes the colors in the list and never touches the numbers. That's what makes it incredibly lightweight.

## What you need

- A Wayland compositor with layer shell support. Cyclorama is tested on Umbriel, niri, Sway, Hyprland and KWin (KDE Plasma). It doesn't work on GNOME.
- [Rust](https://rustup.rs), to build it.

## Install

```bash
git clone https://github.com/beefsizzle/cyclorama.git
cd cyclorama
cargo install --path .
```

This puts the program in `~/.cargo/bin`.

## Set the wallpaper

Open the list of wallpapers:

```bash
cyclorama
```

Choose one with the arrow keys and press Enter to set it. Press `s` to stop the wallpaper and `q` to close the list. The wallpaper stays when you close the terminal.

![The list in a terminal. The wallpaper you choose moves in the preview, and Enter puts it on the desktop](examples/list.gif)

The preview is sharp in terminals that can show pictures, such as Ghostty and Kitty. In other terminals you see large blocks instead, but the wallpaper itself is always sharp.

The list shows the wallpapers in the folder you're in, in the folder of your last wallpaper and in `~/.local/share/cyclorama`, where the examples are. If you delete an example, it stays away.

You can also set a wallpaper without the list:

```bash
cyclorama run examples/coastal_bridge.png
```

Press Ctrl+C to stop it. To change the wallpaper, run the command again with another picture. You don't have to stop the first one.

Cyclorama remembers your last wallpaper. To start it with your desktop, add this to your compositor's autostart:

```bash
~/.cargo/bin/cyclorama run
```

## Animate your own picture

You need an AI chatbot that can read images. To practice first, use a picture from `examples/originals`.

1. Open the list with `cyclorama` and press `n`.
2. Choose your picture. The list shows the pictures in the folder you're in and in your Pictures and Downloads folders. To get a picture from another folder, press `f`. You can also drop a picture on the window.
3. Press `g` and paste the picture in the chat. It has a grid that helps the chatbot find its way around it.
4. Press `p` and paste the prompt in the same message.
5. Copy the chatbot's whole answer and paste it in Cyclorama. You then see your wallpaper move.
6. Press `m` to see which parts move. Each part gets its own color, and everything else turns gray. Press `m` again to go back.
7. Press Enter, give it a name and press Enter again.

If the chatbot made a mistake, press `c` to copy a message about it. Paste that in the chat, and paste the new answer in Cyclorama.

To copy the picture you need `wl-clipboard`. Without it, upload the file that Cyclorama shows you.

Your wallpapers are saved in `~/.local/share/cyclorama`, together with the original pictures and the chatbot's answers.

To change a wallpaper later, choose it in the list and press `r`. The steps are the same, but the prompt now has the recipe of your wallpaper in it. Write what you want to change below it, such as "make the smoke slower". This works for wallpapers that have their original picture and recipe saved.

You can also make a wallpaper without the list:

```bash
cyclorama grid picture.jpg
cyclorama bake picture.jpg recipe.toml -o wallpaper
```

The first command makes `picture_grid.png`. Give it to the chatbot with the prompt in [`prompts/convert_wallpaper.md`](prompts/convert_wallpaper.md), and save the answer as `recipe.toml` before you use the second one.

## Change the settings

Choose a wallpaper in the list and press `e`. The left and right arrow keys change a setting, and the wallpaper on your screen follows along. Press `u` to undo all your changes.

The settings are in a `.toml` file with the same name as the picture, so you can also change them in a text editor:

| Setting | What it does |
|---|---|
| `scale` | `cover` fills the screen, `contain` shows the whole picture, `integer` keeps every pixel the same size, `stretch` ignores the shape of the picture |
| `background` | The color around the picture in `contain` and `integer`, as `[red, green, blue]` |
| `fps` | Frames per second |
| `blend` | `true` for smooth color changes, `false` for steps |
| `crisp` | `true` for sharper pixels, `false` for a softer look and less memory |
| `rate` | How fast one part of the picture moves. The list shows it next to the name of the part |

If you used a text editor, load the changes afterwards:

```bash
pkill -USR1 cyclorama
```

If the wallpaper doesn't change, choose it in the list. If there is a mistake in the file, the list shows where.

## Open older formats

Cyclorama also opens Deluxe Paint pictures (`.lbm`, `.bbm`, `.iff`) and CanvasCycle files (`.json`). To change their settings, convert them first:

```bash
cyclorama convert picture.lbm -o wallpaper
```

## Memory and processor use

Cyclorama uses about 10–16 MB of memory on one screen and 14–24 MB on two. A wallpaper where most of the picture moves uses more: the aurora takes 23 MB on one screen and 41 MB on two. With `crisp` set to `false`, the examples use less than 10 MB on one screen.

It uses less than 1% of one processor core. On Umbriel, niri and Sway it also rests while a fullscreen window covers it.

## License

[MIT](LICENSE)

## LLM usage

cyclorama is written with the help of an LLM, through a harness. Every change is built, reviewed and used every day on an Intel/Nvidia laptop and an all-AMD desktop before it ships.
