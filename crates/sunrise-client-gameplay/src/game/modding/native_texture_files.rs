//! `BlockEntityDrawContext::textured_quad_file`: a mod's own texture file drawn on a quad
//! (`native_draw_texture_quad`). The texture id `mymod:render/flame` is the PNG
//! `assets/mymod/textures/render/flame.png` of the active pack stack, which the client reads and
//! uploads on the first frame a mod draws it and again after every resource reload
//! (`hud::FileTextures`). The quad then draws through `textured_quad`'s path, so the file samples
//! with its own mip chain and the game's entity pipeline.
use crate::game::ClientGame;
use mod_api::Identifier;
use sunrise_client::hud::{FileTexture, dynamic_textures::Command};

impl ClientGame<'_> {
    /// The handle of texture file `id` for this resource load, loading it when no quad has drawn
    /// it yet: `None` when the stack holds no such image, when the frame that read it has not
    /// uploaded it yet, or when no renderer names the textures. A miss is logged once per
    /// resource load, naming the mod whose renderer asked.
    pub(in crate::game) fn texture_file_handle(
        &self,
        texture: &str,
        id: &Identifier,
    ) -> Option<u64> {
        if let Some(renderer) = &self.client.renderer.0 {
            self.client
                .file_textures
                .borrow_mut()
                .bind(renderer.hud.dynamic().id(), renderer.max_texture_side());
        }
        let answer = self.client.file_textures.borrow_mut().handle(
            self.client.gui.atlas.revision,
            id,
            &self.common.pack.source,
        );
        match answer {
            FileTexture::Drawn(handle) => Some(handle),
            FileTexture::Uploading => None,
            FileTexture::Missing { first } => {
                if first {
                    log::warn!(
                        "{}: texture {texture} is not in this resource load; nothing is drawn",
                        mod_api::content::crash::current_native_mod().unwrap_or("a mod")
                    );
                }
                None
            }
        }
    }

    /// The texture file commands made since the last frame, for this frame's batch.
    pub(in crate::game) fn texture_file_commands(&mut self, commands: &mut Vec<Command>) {
        self.client.file_textures.get_mut().take_commands(commands);
    }
}
