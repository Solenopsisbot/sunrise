package dev.sunriselab.parity;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.textures.GpuTexture;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Locale;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.renderer.Lightmap;
import net.minecraft.client.renderer.state.LightmapRenderState;
import org.joml.Vector3f;

/** Vanilla 26.3 draws its light texture per case once the title shows; tools/test_lightmap_parity.py runs it. */
public final class VanillaLightmapCapture {
    private static final String TAG = "[VanillaLightmapCapture] ";

    public static void main(String[] args) throws Exception {
        Path cases = Path.of(System.getProperty("sunrise.lightmap.cases"));
        Path out = Path.of(System.getProperty("sunrise.lightmap.out"));
        JsonObject json = JsonParser.parseString(Files.readString(cases)).getAsJsonObject();
        Thread waiter = new Thread(() -> {
            try {
                Minecraft mc = waitForTitle();
                mc.execute(() -> capture(mc, json, out));
            } catch (Throwable t) {
                t.printStackTrace();
                System.exit(1);
            }
        }, "sunrise-vanilla-lightmap-capture");
        waiter.setDaemon(true);
        waiter.start();
        net.minecraft.client.main.Main.main(args);
    }

    private static Minecraft waitForTitle() throws InterruptedException {
        while (true) {
            Thread.sleep(100);
            Minecraft mc = Minecraft.getInstance();
            if (mc != null && mc.gui != null && mc.gui.overlay() == null && mc.gui.screen() instanceof TitleScreen) {
                return mc;
            }
        }
    }

    /** Draws every case and reads it back; the copies end on the render thread, the last one writes `out`. */
    private static void capture(Minecraft mc, JsonObject cases, Path out) {
        JsonObject result = new JsonObject();
        int[] left = {cases.size()};
        for (Map.Entry<String, JsonElement> entry : cases.entrySet()) {
            JsonObject inputs = entry.getValue().getAsJsonObject().getAsJsonObject("inputs");
            Lightmap lightmap = new Lightmap();
            lightmap.render(state(inputs));
            GpuTexture texture = texture(lightmap);
            int bytes = Lightmap.TEXTURE_SIZE * Lightmap.TEXTURE_SIZE * texture.getFormat().blockSize();
            var device = RenderSystem.getDevice();
            GpuBuffer buffer = device.createBuffer(() -> "Sunrise lightmap capture", GpuBuffer.USAGE_MAP_READ | GpuBuffer.USAGE_COPY_DST, bytes);
            device.createCommandEncoder().copyTextureToBuffer(texture, buffer, 0L, () -> {
                StringBuilder hex = new StringBuilder();
                try (var read = buffer.map(true, false)) {
                    for (int i = 0; i < bytes; i++) {
                        hex.append(String.format(Locale.ROOT, "%02x", read.data().get(i) & 0xff));
                    }
                }
                buffer.close();
                lightmap.close();
                JsonObject captured = new JsonObject();
                captured.add("inputs", inputs);
                captured.addProperty("format", texture.getFormat().toString());
                captured.addProperty("texels", hex.toString());
                result.add(entry.getKey(), captured);
                if (--left[0] == 0) {
                    try {
                        Files.writeString(out, result + "\n", StandardCharsets.UTF_8);
                    } catch (IOException e) {
                        throw new UncheckedIOException(e);
                    }
                    System.out.println(TAG + "done");
                    mc.stop();
                }
            }, 0);
        }
    }

    private static LightmapRenderState state(JsonObject inputs) {
        LightmapRenderState state = new LightmapRenderState();
        state.needsUpdate = true;
        state.skyFactor = number(inputs, "sky_factor");
        state.blockFactor = number(inputs, "block_factor");
        state.nightVisionEffectIntensity = number(inputs, "night_vision");
        state.darknessEffectScale = number(inputs, "darkness");
        state.bossOverlayWorldDarkening = number(inputs, "boss_darkening");
        state.brightness = number(inputs, "brightness");
        state.blockLightTint = colour(inputs, "block_light_tint");
        state.skyLightColor = colour(inputs, "sky_light_color");
        state.ambientColor = colour(inputs, "ambient_color");
        state.nightVisionColor = colour(inputs, "night_vision_color");
        return state;
    }

    private static float number(JsonObject inputs, String name) {
        return Float.intBitsToFloat(inputs.get(name).getAsInt());
    }

    private static Vector3f colour(JsonObject inputs, String name) {
        JsonArray bits = inputs.getAsJsonArray(name);
        return new Vector3f(Float.intBitsToFloat(bits.get(0).getAsInt()), Float.intBitsToFloat(bits.get(1).getAsInt()),
                Float.intBitsToFloat(bits.get(2).getAsInt()));
    }

    /** Lightmap.texture, which nothing outside the class reads. */
    private static GpuTexture texture(Lightmap lightmap) {
        try {
            Field field = Lightmap.class.getDeclaredField("texture");
            field.setAccessible(true);
            return (GpuTexture) field.get(lightmap);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }
}
