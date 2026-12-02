//! The texture files a client mod draws on its own quads
//! (`BlockEntityDrawContext::textured_quad_file`): texture id `mymod:render/flame` is the PNG
//! `assets/mymod/textures/render/flame.png` of the active pack stack, read and decoded once per
//! resource load with the mip chain vanilla's `MipmapGenerator` makes for a standalone texture,
//! and uploaded as the GPU texture a dynamic-texture quad samples
//! ([`super::dynamic_textures`]). A quad names its texture by handle in its vertices, so the draw
//! is `textured_quad`'s: the entity pipeline with the texture's own bind group. Unlike an atlas
//! sprite, the file need not be listed in an atlas, so its folder, its size and its animation
//! layout are the mod's own.
use super::dynamic_textures::{Command, full_chain, level_side, next_id};
use crate::resource_source::ResourceSource;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use sunrise_core::identifier::Identifier;

/// A texture file's pixels as the stack decoded them: `size` RGBA pixels, row by row from the
/// top left, and the mip levels below that image, each a side halved (rounded down, at least 1),
/// level 0 first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileImage {
    pub size: [u32; 2],
    pub levels: Vec<Vec<u8>>,
}

impl FileImage {
    /// `pixels` of `size` with the mip chain vanilla makes for a standalone texture: every level
    /// whose sides both stay at least 1, so the last is 1 texel big. Colours average in linear
    /// light and a cutout keeps its coverage, as the atlas's sprites do
    /// ([`crate::mipmap::generate`]).
    pub fn with_mips(size: [u32; 2], pixels: Vec<u8>, settings: crate::mipmap::Settings) -> Self {
        let shortest = size[0].min(size[1]).max(1);
        // One level per halving of the shortest side, so every level's sides are at least one
        // texel: the last level is 1 x 1, or 1 texel on the short side.
        let chain = full_chain([shortest, shortest]);
        let base = crate::mipmap::Image {
            width: size[0],
            height: size[1],
            pixels: pixels.as_chunks::<4>().0.to_vec(),
        };
        let settings = crate::mipmap::Settings {
            has_transparent: base.pixels.iter().any(|p| p[3] == 0),
            ..settings
        };
        let levels: Vec<Vec<u8>> = crate::mipmap::generate(base, chain - 1, settings)
            .into_iter()
            .map(|level| level.pixels.into_iter().flatten().collect())
            .collect();
        Self { size, levels }
    }
}

/// What [`FileTextures::handle`] answers for a texture file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileTexture {
    /// The handle to draw the quad with: the texture is on the GPU.
    Drawn(u64),
    /// Read and queued this frame: its GPU texture is made before the next frame, so the quad
    /// waits rather than showing the missing texture for one frame.
    Uploading,
    /// The stack holds no such image, it cannot be decoded, or a side does not fit the device:
    /// nothing is ever drawn for it. `first` is set the first time this resource load asks, so the
    /// caller logs a mod's missing texture once instead of every frame.
    Missing { first: bool },
}

/// The texture files this resource load has uploaded, by texture id.
#[derive(Default)]
pub struct FileTextures {
    /// The [`super::dynamic_textures::Store`] these handles name; none until a renderer is bound.
    store: Option<u64>,
    max_side: u32,
    /// [`HudAtlas::revision`](super::HudAtlas) of the resource load the images were read in.
    revision: u64,
    /// Each name a mod has drawn, as it spelled it, and the id it names: a quad's lookup is a
    /// `str` hash and a shared id, with no name built a frame.
    spellings: HashMap<Box<str>, Identifier>,
    files: BTreeMap<Identifier, u64>,
    /// The files uploaded since the caller last took the commands: their GPU textures are made
    /// before the frame after it.
    queued: BTreeSet<Identifier>,
    /// The ids this load found no readable, uploadable file for: read once, then answered from
    /// here, so a quad of a missing texture costs one lookup a frame.
    missing: BTreeSet<Identifier>,
    /// The names that are no texture id at all (a mod's bug): answered as missing without trying
    /// again or logging every frame.
    refused: BTreeSet<Box<str>>,
    commands: Vec<Command>,
}

impl FileTextures {
    /// The renderer's dynamic texture store and its device's largest 2D texture side, read once a
    /// renderer as [`super::dynamic_textures::DynamicTextures::bind`] does. A store that is not
    /// the one these handles were made in is a new device: every texture is named again.
    pub fn bind(&mut self, store: u64, max_side: u32) {
        if self.store == Some(store) {
            return;
        }
        self.store = Some(store);
        self.max_side = max_side;
        for (_, handle) in std::mem::take(&mut self.files) {
            self.commands.push(Command::Release { handle });
        }
        self.queued.clear();
    }

    /// The texture file `texture` for resource load `revision`, read and uploaded the first time
    /// that load asks for it: `mymod:render/flame` is `assets/mymod/textures/render/flame.png`,
    /// `entity/golem` vanilla's `assets/minecraft/textures/entity/golem.png`, and either spelling
    /// of one file is that file. The frame that reads it answers [`FileTexture::Uploading`]; from
    /// the next it answers the handle to draw.
    pub fn handle(&mut self, revision: u64, texture: &str, root: &ResourceSource) -> FileTexture {
        if self.store.is_none() {
            return FileTexture::Missing { first: false };
        }
        if revision != self.revision {
            for (_, handle) in std::mem::take(&mut self.files) {
                self.commands.push(Command::Release { handle });
            }
            self.queued.clear();
            self.missing.clear();
            self.refused.clear();
            self.revision = revision;
        }
        let Some(id) = self.id_of(texture) else {
            return FileTexture::Missing {
                first: self.refused.insert(texture.into()),
            };
        };
        if let Some(&handle) = self.files.get(&id) {
            return if self.queued.contains(&id) {
                FileTexture::Uploading
            } else {
                FileTexture::Drawn(handle)
            };
        }
        if self.missing.contains(&id) {
            return FileTexture::Missing { first: false };
        }
        match read_file(root, &id, self.max_side).and_then(|image| self.uploaded(&id, image)) {
            Some(_) => FileTexture::Uploading,
            None => {
                self.missing.insert(id);
                FileTexture::Missing { first: true }
            }
        }
    }

    /// The id `texture` names, read once a spelling: a name with no namespace is `minecraft`'s,
    /// as [`Identifier::parse`] reads it.
    fn id_of(&mut self, texture: &str) -> Option<Identifier> {
        if let Some(id) = self.spellings.get(texture) {
            return Some(id.clone());
        }
        let id = Identifier::parse(texture).ok()?;
        self.spellings.insert(texture.into(), id.clone());
        Some(id)
    }

    /// The queued creates and writes, in the order the files were first drawn, for this frame's
    /// batch: the render thread applies them before the frame's draws, as the dynamic textures'.
    pub fn take_commands(&mut self, out: &mut Vec<Command>) {
        out.append(&mut self.commands);
        self.queued.clear();
    }

    /// Queue `id`'s image as a GPU texture of `image`'s mip chain, or `None` when a level's bytes
    /// are not its size. The image's sides were checked against the device's limit before its mip
    /// chain was built ([`read_file`]).
    fn uploaded(&mut self, id: &Identifier, image: FileImage) -> Option<u64> {
        let [width, height] = image.size;
        let ok = !image.levels.is_empty()
            && image.levels.iter().enumerate().all(|(level, pixels)| {
                let level = level as u32;
                pixels.len() == (level_side(width, level) * level_side(height, level) * 4) as usize
            });
        if !ok {
            return None;
        }
        let handle = next_id();
        let mip_levels = image.levels.len() as u32;
        let mut levels = image.levels.into_iter();
        let base = levels.next()?;
        self.commands.push(Command::Create {
            handle,
            size: image.size,
            mip_levels,
            rgba: base,
        });
        for (level, rgba) in levels.enumerate() {
            let level = level as u32 + 1;
            self.commands.push(Command::Write {
                handle,
                mip_level: level,
                origin: [0, 0],
                size: [level_side(width, level), level_side(height, level)],
                rgba,
            });
        }
        self.files.insert(id.clone(), handle);
        self.queued.insert(id.clone());
        Some(handle)
    }
}

/// `id`'s image and the mip settings its `.png.mcmeta` asks for, from the first root of `root`
/// that holds the file: `None` when it is not there, cannot be decoded, or is a side past the
/// device's largest texture (no mip chain is built for an image that cannot be uploaded).
fn read_file(root: &ResourceSource, id: &Identifier, max_side: u32) -> Option<FileImage> {
    let path = crate::atlas_sources::texture_resource(id.as_str(), "textures");
    let bytes = root.read(&path).ok()?;
    let (width, height, pixels) = super::decode_bytes(&bytes).ok()?;
    if width == 0 || height == 0 || width > max_side || height > max_side {
        return None;
    }
    Some(FileImage::with_mips(
        [width, height],
        pixels,
        mip_settings(root, &format!("{path}.mcmeta")),
    ))
}

/// The `texture` section of a standalone texture's `.png.mcmeta` as vanilla reads it for the mip
/// levels of a texture it loads (`TextureMetadataSection`, `MipmapStrategy`). A file with no
/// section, an unreadable one, or a value vanilla's codec refuses takes the defaults, as
/// [`super::TextureFlags::read_mcmeta`] takes them for its two flags.
fn mip_settings(root: &ResourceSource, mcmeta: &str) -> crate::mipmap::Settings {
    let Some(meta) = root
        .read_to_string(mcmeta)
        .ok()
        .and_then(|json| crate::packs::first_json::<serde_json::Value>(json.as_bytes()).ok())
    else {
        return crate::mipmap::Settings::default();
    };
    meta.get("texture")
        .map(crate::mipmap::Settings::from_texture_section)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack root holding one 4 x 4 PNG, its pixels `pixel`, at `texture`'s file.
    fn root(name: &str, pixel: [u8; 4]) -> (std::path::PathBuf, ResourceSource) {
        let dir = std::env::temp_dir().join(format!(
            "sunrise-file-texture-{name}-{}",
            std::process::id()
        ));
        let path = dir.join("assets/demo/textures/render/flame.png");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut encoder = png::Encoder::new(std::fs::File::create(path).unwrap(), 4, 4);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixel.repeat(16))
            .unwrap();
        let source = ResourceSource::directory(dir.clone());
        (dir, source)
    }

    fn texture() -> &'static str {
        "demo:render/flame"
    }

    fn commands(files: &mut FileTextures) -> Vec<Command> {
        let mut out = Vec::new();
        files.take_commands(&mut out);
        out
    }

    /// A texture file is read once per resource load: its base level and every mip level below it
    /// are uploaded for the handle the quad names, and the same load answers that handle again
    /// without reading the file; the next load reads it again under a handle of its own.
    #[test]
    fn a_texture_file_uploads_its_mip_chain_once_per_resource_load() {
        let (dir, source) = root("mips", [10, 20, 30, 255]);
        let mut files = FileTextures::default();
        files.bind(1, 128);
        assert_eq!(
            files.handle(7, texture(), &source),
            FileTexture::Uploading,
            "the frame that reads the file draws nothing yet"
        );
        let queued = commands(&mut files);
        let [
            Command::Create {
                handle,
                size,
                mip_levels,
                rgba,
            },
            Command::Write {
                mip_level: 1,
                size: first,
                ..
            },
            Command::Write {
                mip_level: 2,
                size: last,
                ..
            },
        ] = queued.as_slice()
        else {
            panic!("a create and one write a level below it: {queued:?}");
        };
        let handle = *handle;
        assert_eq!(*size, [4, 4]);
        assert_eq!(*rgba, [10, 20, 30, 255].repeat(16), "level 0 is the file");
        assert_eq!(*mip_levels, 3, "4, 2 and 1 texels a side");
        assert_eq!((*first, *last), ([2, 2], [1, 1]));
        assert_eq!(
            files.handle(7, texture(), &source),
            FileTexture::Drawn(handle)
        );
        assert!(commands(&mut files).is_empty(), "one read a resource load");
        assert_eq!(
            files.handle(8, texture(), &source),
            FileTexture::Uploading,
            "a reload reads the file again"
        );
        let queued = commands(&mut files);
        assert_eq!(queued[0], Command::Release { handle });
        assert!(matches!(queued[1], Command::Create { handle: h, .. } if h != handle));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A texture the stack does not hold is a miss once: the first answer says so (the log line
    /// names the mod), the rest of the load answers from the miss without reading again. A name
    /// that is no id at all is answered the same way.
    #[test]
    fn a_missing_texture_file_is_a_miss_once_per_resource_load() {
        let (dir, source) = root("missing", [1, 2, 3, 255]);
        let mut files = FileTextures::default();
        files.bind(1, 128);
        for gone in ["demo:render/gone", "not a name"] {
            assert_eq!(
                files.handle(7, gone, &source),
                FileTexture::Missing { first: true },
                "{gone}"
            );
            assert_eq!(
                files.handle(7, gone, &source),
                FileTexture::Missing { first: false },
                "the second lookup is answered from the miss: {gone}"
            );
        }
        assert!(commands(&mut files).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An image whose side is past the device's largest texture is a miss, not an upload the
    /// device would refuse: nothing is queued.
    #[test]
    fn an_image_past_the_devices_texture_size_is_a_miss() {
        let (dir, source) = root("huge", [9, 9, 9, 255]);
        let mut files = FileTextures::default();
        files.bind(1, 2);
        assert_eq!(
            files.handle(7, texture(), &source),
            FileTexture::Missing { first: true }
        );
        assert!(commands(&mut files).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
