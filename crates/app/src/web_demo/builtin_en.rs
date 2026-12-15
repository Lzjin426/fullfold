//! 网页演示内置样本的英文文案（24 图 + 4 篇剪藏 + 高亮批注）。

use super::builtin::ArticleSeed;

pub(super) struct ImageCopy {
    pub title: &'static str,
    pub note: &'static str,
    pub tags: &'static [&'static str],
}

const fn copy(
    title: &'static str,
    note: &'static str,
    tags: &'static [&'static str],
) -> ImageCopy {
    ImageCopy { title, note, tags }
}

pub(super) fn image_copy(file: &str) -> ImageCopy {
    match file {
        "web_01_cobalt_fold.webp" => copy(
            "Concrete Folds under a Cobalt Sky",
            "A low-angle concrete fold slices the sky into sharp triangles, with cobalt blue and warm gray colliding as cleanly as a color card.",
            &["Architecture", "Minimal", "Blue Tones", "Light & Shadow"],
        ),
        "web_02_clay_sunlight.webp" => copy(
            "Slant of Sunlight on a Beige Wall",
            "A diagonal shaft of warm sun softens the grain of a beige wall—an ideal reference for a room's base tone.",
            &["Architecture", "Light & Shadow", "Minimal", "Terracotta"],
        ),
        "web_03_three_windows.webp" => copy(
            "White Wall and Three Windows",
            "A white wall with three windows, light and shadow as quiet as a silent film; the ratio of empty space could be lifted straight into a layout.",
            &["Architecture", "Black & White", "Minimal", "Light & Shadow"],
        ),
        "web_04_aegean_arches.webp" => copy(
            "White Aegean Arch and Azure Horizon",
            "A white arch frames a strip of deep blue; both colors are remarkably pure, and the holiday feeling hits immediately.",
            &["Architecture", "Blue Tones", "Minimal", "Coast"],
        ),
        "web_07_tatami_morning.webp" => copy(
            "Japanese Morning Light on Tatami",
            "Morning light stretches the shadows of wooden lattice across tatami, a warm beige order perfect for a Japanese interior proposal.",
            &["Architecture", "Japanese", "Light & Shadow", "Warm Beige"],
        ),
        "web_10_museum_grid.webp" => copy(
            "Skylight Grid Rhythm in an Art Museum",
            "The grille of a museum skylight slices light into even bands, a restrained and refined rhythm of black, white, and gray.",
            &["Architecture", "Geometry", "Black & White", "Minimal"],
        ),
        "web_11_white_gallery.webp" => copy(
            "Airy White Skylight Gallery",
            "A white skylight gallery with nothing superfluous; light itself becomes the exhibit.",
            &["Architecture", "Minimal", "Light & Shadow", "Warm Beige"],
        ),
        "web_14_golden_arcade.webp" => copy(
            "Deep Echoes of a Golden Arcade",
            "Golden arches recede layer by layer as warm light echoes between vaults; the vertical framing feels cinematic.",
            &["Architecture", "Terracotta", "Light & Shadow", "Cinematic"],
        ),
        "web_12_wood_spiral.webp" => copy(
            "Gentle Curves of a Wooden Spiral Stair",
            "A wooden spiral stair winds softly toward the center of the frame; warm orange timber against cool gray walls, quiet yet powerful.",
            &["Architecture", "Curves", "Warm Light", "Cinematic"],
        ),
        "web_17_green_glass.webp" => copy(
            "Teal Glass Vortex",
            "A teal glass vortex like a frozen piece of seawater; its translucent green feels especially cool against the dark ground.",
            &["Still Life", "Glass", "Green Tones", "Abstract"],
        ),
        "web_20_glazed_pots.webp" => copy(
            "Glazed Pottery Trio",
            "A trio of glazed pots in ochre red, mustard yellow, and clay white, lined up like a textbook still-life setup.",
            &["Still Life", "Ceramics", "Color", "Terracotta"],
        ),
        "web_25_brick_seam.webp" => copy(
            "Orange Brick and Blue Seams",
            "An industrial slice of orange brick and blue mortar; two complementaries built into one wall, precise within the roughness.",
            &["Material", "Industrial", "Terracotta", "Texture"],
        ),
        "web_53_balcony_rhythm.webp" => copy(
            "Repetition of Black-and-White Balconies",
            "Black-and-white balconies stacked in geometric order—a textbook of minimalist architectural photography.",
            &["City", "Architecture", "Black & White", "Geometry"],
        ),
        "web_38_green_surge.webp" => copy(
            "Breathing of a Teal Swell",
            "A teal swell catches light along its crest; the whole sea looks like silk turning over.",
            &["Nature", "Ocean", "Green Tones", "Cinematic"],
        ),
        "web_41_fog_firs.webp" => copy(
            "Layers of Firs in Fog",
            "Firs fade one layer after another into the mist; fog washes the green to gray, quiet enough to hear the air.",
            &["Nature", "Forest", "Fog", "Cinematic"],
        ),
        "web_45_dune_wanderer.webp" => copy(
            "Solitary Figure on a Dusk Dune",
            "A lone figure on dusk dunes: the ratio of orange-red ridge to dark silhouette is just right, loneliness at full volume.",
            &["Nature", "Desert", "Cinematic", "Terracotta"],
        ),
        "web_47_indigo_sea.webp" => copy(
            "Calm Sea at Indigo Dusk",
            "An indigo dusk over a calm sea; the horizon nearly dissolves, leaving a single breathing mass of deep blue.",
            &["Nature", "Coast", "Dusk Violet", "Minimal"],
        ),
        "web_48_violet_dusk.webp" => copy(
            "Afterglow on a Violet Sea",
            "Afterglow on a violet sea: a pink-violet gradient burns from the water to the skyline—a perfect dusk palette reference.",
            &["Nature", "Coast", "Dusk Violet", "Cinematic"],
        ),
        "web_27_green_orange_wall.webp" => copy(
            "Green Wall, Orange Window",
            "A green wall and orange window in counterpoint; broad saturated color is cut by the frame into tidy blocks that clash beautifully without shouting.",
            &["Geometry", "Color", "Green Tones", "Architecture"],
        ),
        "web_28_stripe_facade.webp" => copy(
            "Rhythm Study of a Striped Facade",
            "A facade rhythm study: blue, green, cyan, and violet pressed into equal-width stripes, like a score you can hear.",
            &["Geometry", "Color", "Vertical Lines", "Architecture"],
        ),
        "web_31_mono_blocks.webp" => copy(
            "Minimal Black-and-White Light Blocks",
            "Light and dark are cut into a few flat blocks; the composition is stripped down to pure geometry.",
            &["Light & Shadow", "Geometry", "Black & White", "Minimal"],
        ),
        "web_33_pink_cyan_split.webp" => copy(
            "Morning Split of Pink and Teal Walls",
            "Two low-saturation colors meet at a wall corner, gentle as a thin layer of mist.",
            &["Geometry", "Color", "Pink Tones", "Minimal"],
        ),
        "web_37_cobalt_window.webp" => copy(
            "White Window on a Cobalt Wooden Wall",
            "Sunlight draws wood grain out of deep cobalt blue, and the white window becomes a clean viewfinder.",
            &["Geometry", "Color", "Cobalt Blue", "Minimal"],
        ),
        "web_61_blue_night_road.webp" => copy(
            "Reflections on a Blue Night Road",
            "Reflections stretch streetlights into long lines; a point of warm light in a cool blue night, cyber yet restrained.",
            &["City", "Night", "Rain", "Blue Tones"],
        ),
        _ => copy("Untitled", "", &[]),
    }
}

pub(super) fn article_meta(
    seed: ArticleSeed,
) -> Option<(
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
)> {
    Some(match seed {
        ArticleSeed::LocalFirst => (
            "Local-first: Keep Your Work in Your Own Hands",
            "Lin Jianxin",
            "https://example.com/notes/local-first",
            "Cloud services shut down, subscriptions expire; local-first is a software design philosophy that returns data sovereignty to its users.",
            &["Local-first", "Essay"],
            "gallery_botanical",
        ),
        ArticleSeed::ColorSystem => (
            "Color Systems: From Extracted Palettes to Semantic Colors",
            "Chen Mo",
            "https://example.com/design/color-system",
            "Extracting a palette from an image is only the start; what makes an interface stable is organizing color into semantic roles with hierarchy.",
            &["Design Systems", "Color"],
            "cover_typography_grid",
        ),
        ArticleSeed::Snapshot => (
            "Balancing High-Fidelity Clipping and Lightweight Reading",
            "Lin Jianxin",
            "https://example.com/notes/fidelity",
            "The hard part of clipping is not saving a web page, but making it still pleasant to finish reading three months later.",
            &["Web Clipping", "Browser"],
            "cover_ocean_glass",
        ),
        ArticleSeed::PixelAir => (
            "The Sense of Air in Pixel Art",
            "Jiu Hao",
            "https://example.com/art/pixel-air",
            "Pixel art is not the same as crude. Limiting colors and leaving air are the two keys to making an image breathe.",
            &["Pixel", "Illustration"],
            "gallery_pixel_lighthouse",
        ),
    })
}

pub(super) fn article_body(seed: ArticleSeed, base: &str) -> String {
    match seed {
        ArticleSeed::LocalFirst => format!(
            r#"## Who holds the data

We are used to putting our work in the cloud: upload, sync, share. But cloud services shut down, subscriptions expire, and accounts get frozen. When that happens, the copy left on your hard drive is the real master.

> Local-first is not a rejection of the cloud; it means making the local copy the source of truth.

## Three simple rules

- Data always lives as readable files in your own directory;
- Indexes and thumbnails are caches—delete them and they can be rebuilt;
- Migration depends on no company: moving computers is just copying a folder.

![Botanical-style scrapbook illustration]({base}demo-assets/showcase/gallery_botanical.jpg)

## Clipping works the same way

A clip should be like a specimen sheet: the original image, the body text, and the source link all live in the item folder—visible and tangible. The browser extension is only the entrance; the desktop app is home.

> Let the files speak for themselves; software just helps you read them more beautifully.

That is where Fullfold begins."#
        ),
        ArticleSeed::ColorSystem => format!(
            r#"## Pulling color from an image

Designers often do this: see a great image, drop it into an eyedropper, and use its palette to dress an interface. That step is fast, but far from a maintainable color system.

![Bauhaus composition study]({base}demo-assets/showcase/cover_typography_grid.jpg)

## Semantic color: jobs for colors

A palette is only raw material. Real interface colors should be named by their job:

- **surface**: large background areas that set the sense of space;
- **text / text-secondary**: body copy and supporting information;
- **border**: separators and container edges;
- **accent**: actions and emphasis—only one across the whole interface.

> Palette colors answer "what does this brand feel like"; semantic colors answer "what should this area do".

## A practical check

Convert an interface screenshot to grayscale. If the hierarchy is still clear, your color system holds up semantically instead of relying on color to do the work.

A palette extracted from a photo is great for a mood board, but when it becomes tokens, rename every color to a semantic role and write it into the design docs."#
        ),
        ArticleSeed::Snapshot => format!(
            r#"## Saving it is not the same as finishing it

Many clipping tools default to saving the entire page: scripts, ads, pop-ups, tracking pixels all go to disk. Open it three months later and fonts are missing, images are broken—worse than the original page.

## Two paths

One is the high-fidelity snapshot: save the full DOM and stylesheets for a browsing experience close to the original, suited to richly laid-out articles. The other is body extraction: keep only the text and key images as clean Markdown, suited to long-term reading and re-organizing.

> An ideal product keeps both paths: the snapshot handles "as it was", the body handles "easy to read".

![Blue glass and light]({base}demo-assets/showcase/cover_ocean_glass.jpg)

## Offline is the baseline

A high-speed train with no signal, a café with no Wi-Fi—these are the real settings where reading happens. Localizing body text and images matters more than any flashy online feature."#
        ),
        ArticleSeed::PixelAir => format!(
            r#"## Fewer colors mean more restraint

The first lesson of pixel art is limitation: a restricted palette forces you to think about each color's job. The sky does not need ten blues; three gradient steps and one highlight read as more open.

![Pixel lighthouse]({base}demo-assets/showcase/gallery_pixel_lighthouse.jpg)

## Empty space is air

Do not fill in the outline of a cloud; let dithering describe its edge. For the sea, paint only the main band of light and let the viewer's eye complete the rest.

> The "sense of air" in pixel art comes from what you dare not draw.

## A small composition tip

Put the visual focus near a rule-of-thirds line, like this lighthouse. Use warm yellow for the foreground cliff and cool blue for the distant sea; warm against cool, and space appears.

![White arch and sea]({base}demo-assets/showcase/gallery_vertical_arch.jpg)

Look at photography the same way and you will find the rule holds in the real world too: a white wall, a blue sea, and light in between."#
        ),
    }
}

pub(super) fn article_annotations(
    seed: ArticleSeed,
) -> &'static [(&'static str, &'static str, &'static str)] {
    match seed {
        ArticleSeed::LocalFirst => &[
            (
                "Local-first is not a rejection of the cloud; it means making the local copy the source of truth.",
                "yellow",
                "That is the most precise definition of local-first.",
            ),
            (
                "Let the files speak for themselves; software just helps you read them more beautifully.",
                "blue",
                "A line worthy of the website homepage.",
            ),
        ],
        ArticleSeed::ColorSystem => &[
            (
                "Palette colors answer \"what does this brand feel like\"; semantic colors answer \"what should this area do\".",
                "yellow",
                "Worth quoting directly in team reviews.",
            ),
            (
                "If the hierarchy is still clear, your color system holds up semantically instead of relying on color to do the work.",
                "green",
                "A check you can run right away.",
            ),
        ],
        ArticleSeed::Snapshot => &[(
            "An ideal product keeps both paths: the snapshot handles \"as it was\", the body handles \"easy to read\".",
            "pink",
            "Fullfold's two reading modes match this exactly.",
        )],
        ArticleSeed::PixelAir => &[(
            "The \"sense of air\" in pixel art comes from what you dare not draw.",
            "yellow",
            "Negative-space thinking works for typography too.",
        )],
    }
}
