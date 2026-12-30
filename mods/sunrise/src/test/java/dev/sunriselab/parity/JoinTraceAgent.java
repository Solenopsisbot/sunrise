package dev.sunriselab.parity;

import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeModel;
import java.lang.classfile.MethodModel;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.security.ProtectionDomain;
import net.minecraft.network.protocol.BundlePacket;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientboundAddEntityPacket;
import net.minecraft.network.protocol.game.ClientboundLevelChunkWithLightPacket;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.network.ServerGamePacketListenerImpl;

public final class JoinTraceAgent {
    private static final String COMMON = "net/minecraft/server/network/ServerCommonPacketListenerImpl";
    private static final String PLAYER = "net/minecraft/server/network/ServerGamePacketListenerImpl";
    private static final ClassDesc SERVER = ClassDesc.of("net.minecraft.server.MinecraftServer");
    private static final ClassDesc PACKET = ClassDesc.of("net.minecraft.network.protocol.Packet");
    private static final ClassDesc RECORDER = ClassDesc.of("dev.sunriselab.parity.JoinTraceAgent");

    public static void premain(String options, Instrumentation instrumentation) {
        instrumentation.addTransformer(new ClassFileTransformer() {
            @Override
            public byte[] transform(ClassLoader loader, String name, Class<?> redefined,
                                    ProtectionDomain domain, byte[] bytes) {
                if (!COMMON.equals(name) && !PLAYER.equals(name)) return null;
                try {
                    return rewrite(bytes, name);
                } catch (Throwable error) {
                    error.printStackTrace();
                    Runtime.getRuntime().halt(3);
                    return null;
                }
            }
        });
    }

    private static byte[] rewrite(byte[] bytes, String name) {
        ClassFile file = ClassFile.of();
        boolean outbound = COMMON.equals(name);
        int[] hooks = {0};
        byte[] rewritten = file.transformClass(file.parse(bytes), (target, element) -> {
            if (!(element instanceof MethodModel method)) {
                target.with(element);
                return;
            }
            String methodName = method.methodName().stringValue();
            String signature = method.methodType().stringValue();
            boolean selected = outbound
                ? methodName.equals("send") && signature.equals(
                    "(Lnet/minecraft/network/protocol/Packet;Lio/netty/channel/ChannelFutureListener;)V")
                : methodName.equals("handleMovePlayer") || methodName.equals("handleChunkBatchReceived")
                  || methodName.equals("handleAcceptTeleportPacket");
            if (!selected) {
                target.with(element);
                return;
            }
            target.transformMethod(method, (newMethod, part) -> {
                if (part instanceof CodeModel code) {
                    hooks[0]++;
                    newMethod.withCode(body -> {
                        body.aload(0)
                            .getfield(ClassDesc.of("net.minecraft.server.network.ServerCommonPacketListenerImpl"),
                                      "server", SERVER)
                            .aload(1)
                            .aload(0)
                            .invokestatic(RECORDER, outbound ? "outgoing" : "incoming",
                                MethodTypeDesc.of(ConstantDescs.CD_void, SERVER, PACKET, ConstantDescs.CD_Object));
                        for (var instruction : code) body.with(instruction);
                    });
                } else {
                    newMethod.with(part);
                }
            });
        });
        if (hooks[0] != (outbound ? 1 : 3)) {
            throw new IllegalStateException("Unexpected recorder hook count for " + name + ": " + hooks[0]);
        }
        return rewritten;
    }

    public static void incoming(MinecraftServer server, Packet<?> packet, Object listener) {
        if (server.isSameThread() && isGuest(listener)) {
            record(server, "in", packet.getClass().getSimpleName(), "");
        }
    }

    private static boolean isGuest(Object listener) {
        return listener instanceof ServerGamePacketListenerImpl game
            && "Tester0".equals(game.player.getGameProfile().name());
    }

    public static void outgoing(MinecraftServer server, Packet<?> packet, Object listener) {
        if (!isGuest(listener)) return;
        if (packet instanceof BundlePacket<?> bundle) {
            for (Packet<?> child : bundle.subPackets()) outgoing(server, child, listener);
            return;
        }
        String name = packet.getClass().getSimpleName();
        switch (name) {
            case "ClientboundLoginPacket", "ClientboundRespawnPacket", "ClientboundChunkBatchStartPacket", "ClientboundChunkBatchFinishedPacket",
                 "ClientboundSetChunkCacheCenterPacket", "ClientboundPlayerPositionPacket",
                 "ClientboundSetHealthPacket", "ClientboundSetExperiencePacket" ->
                record(server, "out", name, "");
            case "ClientboundLevelChunkWithLightPacket" -> {
                ClientboundLevelChunkWithLightPacket chunk = (ClientboundLevelChunkWithLightPacket) packet;
                record(server, "out", name, chunk.x() + "," + chunk.z());
            }
            case "ClientboundAddEntityPacket" -> {
                ClientboundAddEntityPacket mob = (ClientboundAddEntityPacket) packet;
                record(server, "out", name, mob.getUUID() + " " + mob.getX() + "," + mob.getZ());
            }
            default -> { }
        }
    }

    private static void record(MinecraftServer server, String direction, String packet, String detail) {
        System.out.println(String.format("JOIN_TRACE %d %d %s %s %s",
            server.getTickCount(), server.overworld().getGameTime(), direction, packet, detail));
    }
}
