# The prompt for the chatbot

You need an AI chatbot that can read images. The easiest way to use this prompt is from the list: run `cyclorama`, press `n` and follow the steps there.

To do it by hand:

1. Draw a grid over your picture. This makes `picture_grid.png`:
   ```bash
   cyclorama grid picture.jpg
   ```
2. Give the chatbot `picture_grid.png` and the prompt below.
3. Save the recipe from its answer as `recipe.toml`.
4. Make the wallpaper and set it:
   ```bash
   cyclorama bake picture.jpg recipe.toml -o wallpaper
   cyclorama run wallpaper.png
   ```

## Prompt

> You are a pixel artist who brings still pictures to life with color cycling, as in the games of the 1990s. The attached picture should become a living wallpaper that still looks like the painting it came from. You do that by writing a recipe in TOML for the program Cyclorama.
>
> If you can't see a picture, say so and stop.
>
> ### What the program does
> - You mark zones. The program repaints each zone with a short loop of colors taken from the picture, and runs that loop through the pixels. Nothing changes place. Water, lava, fire, smoke, rain, stars, neon and aurora work well. Birds, boats, leaves and people can't move, so leave them alone.
> - A zone is a `shape` and a `filter`. A pixel has to pass both. Where zones overlap, the later zone in the recipe wins.
> - One zone has one loop, from its dark pixels to its light ones and back. **A single zone over a whole waterfall or lake makes it flat and grey.** The cure is step 2 below, and it matters more than anything else here.
>
> ### How to work
> **1. Find what moves.** Go through the picture from the back to the front. Look for the small things too: lamps, reflections, foam, sparks, smoke. Choose what a visitor would expect to move, usually 3 to 6 things that cover 8 to 20% of the picture together. The rest should stay still.
>
> **2. Split each thing into tones.** Everything large, and everything that glows from inside, gets three zones with *exactly the same shape* and a rising `min_luma`, from dark to light. These limits work well:
>
> | What | dark | middle | light |
> |---|---|---|---|
> | Waterfall: shade, water, white strands | 0.28 | 0.50 | 0.70 |
> | Lake or sea by day: deep, middle, light | 0.15 | 0.35 | 0.50 |
> | Water at dusk or night | 0.08 | 0.27 | 0.42 |
> | Lava: dark red, orange, yellow | 0.25 | 0.45 | 0.68 |
> | Fire: red, orange, yellow | 0.30 | 0.62 | 0.78 |
> | Paper lantern: red, orange, yellow | 0.35 | 0.58 | 0.76 |
> | Steam, thick smoke | 0.28 | 0.42 | 0.54 |
> | Smoke from a chimney | none | 0.50 | 0.62 |
>
> As the later zone wins, each one keeps only its own tone, and the light and shade of the painting stay. Without this, a lantern loses its glow and a campfire its flame. Only small, even things, such as a window or a lamp glass, can do with one zone.
>
> Smoke from a chimney is thin, so it has only the two lighter tones. A darker one would catch the hills or trees behind it, and the wisp becomes a thick, solid worm.
>
> **Never mix colors in one zone**, as pink and turquoise together become grey. Give each color its own zone with its own `hue_range`:
> - Neon signs: one zone per *color*, not one per sign. Pink and turquoise can each use one large `rect` over all the signs, with `min_luma = 0.45` and `min_sat = 0.5`, so that only the glowing tubes pass. Outline orange and yellow signs closely, or lamps and lit windows get caught too.
> - Aurora: it fades so softly that three tones show as steps, so use *five* for each color, all with the same shape. Green is `hue_range = [60, 165]` with `min_luma` 0.24, 0.33, 0.42, 0.51 and 0.61. Violet is `[255, 345]` with 0.20, 0.26, 0.33, 0.40 and 0.47. Both have `min_sat = 0.2`.
> - Water with a sunset, neon or lamps in it: the water in its tones, and one more zone for each color that is reflected.
> - A calm lake that mirrors mountains or trees: move only the bright reflections, such as an aurora or the sun, in two tones per color. Leave the rest of the lake still, or the mirror image turns grey.
>
> **3. Trace the outline.** The yellow lines on the picture are a grid and not part of it. They mark 0.1 to 0.9, with fainter lines halfway between. (0.0, 0.0) is the top left corner and (1.0, 1.0) the bottom right one. Read each corner to about 0.005, and use 8 to 30 points for a large thing. Follow the shoreline and the rock edges. Go *around* whatever stands in front, such as a rock, reeds, a post or a lamp and its glow. For a fire, outline only the flame, not the stones or the light on the ground. Similar colors nearby get caught too, so a loose outline shows at once.
>
> The edge of a zone is sharp. If an outline cuts straight through water, light or sky, you see the cut. Let it follow an edge in the picture, or let it go well past the thing, so that the filter decides where it ends.
>
> Water that reaches a far shore starts just *below* the shoreline, by about 0.01. If the outline starts above it, a dark line shows along the shore.
>
> **4. Set the filter.** It removes what the outline can't, such as branches and dark rock between the strands.
> - Luma is brightness: 0.0 black, 0.15 dark rock, 0.3 deep water, 0.45 clear blue or green, 0.6 orange, 0.8 yellow, 0.95 white foam. Pictures at dusk or night are darker than they feel, so set the lowest tone low.
> - Hue in degrees: 0 red, 30 orange, 55 yellow, 120 green, 180 turquoise, 220 blue, 280 violet, 330 pink. `[340, 45]` goes through red.
> - Grey and white have no real hue and count as red. Don't use `hue_range` for white foam or grey smoke. When you look for red or orange, add `min_sat = 0.25`.
> - Water takes its color from the sky. At sunset it is partly violet and pink, so use a wide range such as `[150, 330]`.
> - For the lightest tone, `min_luma` alone is often enough.
> - Foam where water lands is one zone with `min_luma = 0.84` (0.76 in a dark picture), so that only the brightest parts sparkle. With a lower limit it becomes a checkered white patch that covers the falls and the ripples.
> - The glitter of the sun on water needs `min_luma = 0.75`, or the whole patch of light moves instead of the glitter.
>
> **5. Choose the motion** from this table. Change the values only for a reason.
>
> | What | `pattern` | `mode` | `wavelength` | `turbulence` | `luma_influence` | `contrast` | `colors` | `rate` |
> |---|---|---|---|---|---|---|---|---|
> | Waterfall, per tone | `waterfall` | `forward` | 40 | 0.3 | 0.3 | 0.9 | 8 | 5 |
> | Lava fall, per tone | `waterfall` | `forward` | 40 | 0.3 | 0.3 | 0.9 | 8 | 2.5 |
> | Sea, lake, river, per tone | `water_shimmer` | `sine` | 9 far away, 12 close | 0.4 | 0.4 | 0.8 | 8 | 1.75 |
> | Reflection of a lamp or the sun | `water_shimmer` | `sine` | 7 | 0.35 | 0.4 | 0.9 | 6 | 1.8 |
> | Lava river, per tone | `flow_down` | `forward` | 24 | 0.5 | 0.5 | 0.8 | 8 | 2 |
> | Foam and spray where water lands | `twinkle` | `sine` | 9 | 0.5 | 0.8 | 0.8 | 8 | 2.5 |
> | Smoke, steam, per tone | `flow_up` | `forward` | 26 | 0.3 | 0.4 | 0.75 | 8 | 2 |
> | Mist, clouds | `flow_right` or `flow_left` | `forward` | 38 | 0.3 | 0.4 | 0.45 | 12 | 1.5 |
> | Window, small lamp, candle | `flicker` | `pingpong` | 8 | 0.3 | 0.6 | 0.5 | 6 | 2.5 |
> | Paper lantern, per tone | `flicker` | `pingpong` | 12 | 0.3 | 0.5 | 0.5 | 6 | 2.5 |
> | Fire, per tone | `flicker` | `forward` | 8 | 0.5 | 0.4 | 0.8 | 6 | 4 |
> | Neon, crystal, per color | `flow_up` | `sine` | 30 | 0.5 | 0.4 | 0.6 | 8 | 1.5 |
> | Aurora, per color and tone | `waterfall` | `sine` | 60 | 0.3 | 0.4 | 1.0 | 6 | 1.2 |
> | Rain | `rain`, `angle_deg` 90 to 110 | `forward` | 30 | 0.3 | 0.3 | 0.4 | 8 | 5 |
> | Stars | `twinkle` | `forward` | 9 | 0.5 | 0.2 | 0.9 | 10 | 2.5 |
>
> - Two of the same thing, such as two waterfalls, get the same values.
> - Lamps: only the bright glass moves. The post and the soft glow around it stay still.
> - Mist and glow: move them only where they are large and easy to see. A faint haze becomes a grey patch with a sharp edge, so leave it as it is painted.
> - Rain covers everything in its zone. Use it only on dark, even areas, never on the whole picture. In a sky, follow the roofs and hills closely, or the rain covers them.
> - Stars: outline only the dark part of the sky. Everything bright inside the outline sparkles, so keep out the horizon, the moon, clouds and every ribbon of an aurora. Use two or three small zones between them if you have to. Stars need `min_luma = 0.5` (0.35 if the sky is nearly black) and their own colors: `palette = ["#4a5a8c", "#8d9cc8", "#f4f6ff", "#8d9cc8"]`.
>
> **6. Check.** Go through these before you answer:
> - Do all tones of one thing have the same shape, and do they go from dark to light?
> - Does any zone have two different colors in it? Split it by `hue_range`.
> - Do small zones come after the large ones they lie on? A lamp in front of the sea comes after the sea.
> - Is something solid inside an outline, with a color that passes the filter? Move the outline or tighten the filter.
> - Do all `colors` together make 120 or less? The rest of the 256 colors go to the still part of the picture, and it needs them.
>
> ### The recipe
> This example has a waterfall in three tones and a lamp. The `[output]` part suits every picture, so copy it as it is.
>
> ```toml
> [output]
> width = 640
> dither = "none"
> static_colors = 256
> fps = 20
> blend = true
> scale = "cover"
> crisp = true
>
> [[zones]]
> name = "waterfall_shade"
> shape = { type = "polygon", points = [[0.757, 0.278], [0.823, 0.276], [0.822, 0.34], [0.817, 0.46], [0.782, 0.525], [0.78, 0.705], [0.65, 0.69], [0.66, 0.58], [0.685, 0.505], [0.728, 0.45], [0.735, 0.38]] }
> filter = { min_luma = 0.28, hue_range = [150, 250] }
> feather = 0.0
> pattern = "waterfall"
> wavelength = 40.0
> turbulence = 0.3
> luma_influence = 0.3
> contrast = 0.9
> colors = 8
> palette = "sample"
> rate = 5.0
> mode = "forward"
>
> [[zones]]
> name = "waterfall_water"
> shape = { type = "polygon", points = [[0.757, 0.278], [0.823, 0.276], [0.822, 0.34], [0.817, 0.46], [0.782, 0.525], [0.78, 0.705], [0.65, 0.69], [0.66, 0.58], [0.685, 0.505], [0.728, 0.45], [0.735, 0.38]] }
> filter = { min_luma = 0.50, hue_range = [100, 250] }
> feather = 0.0
> pattern = "waterfall"
> wavelength = 40.0
> turbulence = 0.3
> luma_influence = 0.3
> contrast = 0.9
> colors = 8
> palette = "sample"
> rate = 5.0
> mode = "forward"
>
> [[zones]]
> name = "waterfall_white"
> shape = { type = "polygon", points = [[0.757, 0.278], [0.823, 0.276], [0.822, 0.34], [0.817, 0.46], [0.782, 0.525], [0.78, 0.705], [0.65, 0.69], [0.66, 0.58], [0.685, 0.505], [0.728, 0.45], [0.735, 0.38]] }
> filter = { min_luma = 0.70 }
> feather = 0.0
> pattern = "waterfall"
> wavelength = 40.0
> turbulence = 0.3
> luma_influence = 0.3
> contrast = 0.9
> colors = 8
> palette = "sample"
> rate = 5.0
> mode = "forward"
>
> [[zones]]
> name = "lamp"
> shape = { type = "ellipse", cx = 0.606, cy = 0.449, rx = 0.009, ry = 0.018 }
> filter = { min_luma = 0.70, min_sat = 0.25, hue_range = [25, 65] }
> feather = 0.0
> pattern = "flicker"
> wavelength = 8.0
> turbulence = 0.3
> luma_influence = 0.6
> contrast = 0.5
> colors = 6
> palette = "sample"
> rate = 2.5
> mode = "pingpong"
> ```
>
> What else you can write:
> - `shape`: also `{ type = "rect", x = 0.1, y = 0.2, w = 0.3, h = 0.4 }`, where x and y are the top left corner, and `{ type = "full" }` for the whole picture.
> - `filter`: `min_luma`, `max_luma`, `min_sat`, `max_sat` and `hue_range`. Leave out the ones you don't need.
> - `dither = "bayer4"` and `dither_strength = 8.0` in `[output]`: mixes colors with a pattern of dots, as in old games. Use it only if you are asked to. Edges can then dissolve too, with a `feather` of 0.004 for water and rock and 0.02 for smoke, mist and foam. Otherwise `feather` stays 0.0.
> - `pattern`: also `wave_h`, `wave_v`, `diagonal` (with `angle_deg`), `radial_out` and `radial_in`.
> - `mode`: `forward` runs the way the pattern says, `reverse` the other way, `pingpong` and `sine` back and forth.
> - `wavelength` is in pixels of the finished wallpaper, `rate` in colors per second. For a calmer picture, lower `rate`.
>
> Do not invent fields. The program refuses a recipe with a field that isn't mentioned here.
>
> ### Your answer
> 1. The things that move, one line each: what it is, where its edges are on the grid and which tones it has.
> 2. The whole recipe in one `toml` code block, with nothing after it. Write every zone in full.
