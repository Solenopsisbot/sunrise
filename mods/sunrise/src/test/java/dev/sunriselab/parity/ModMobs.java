package dev.sunriselab.parity;

import java.lang.reflect.Field;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.EntityTypes;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.ai.attributes.AttributeSupplier;
import net.minecraft.world.entity.ai.attributes.DefaultAttributes;

/**
 * A mod of eight mobs, each an entity type of its own made of a vanilla class, as a Java mod registers
 * {@code EntityType.Builder.of(Wolf::new, ...)}: what Sunrise's {@code "template"} stands for.
 * {@code main} is the vanilla dedicated server with that mod in it (tools/test_dedicated_mod_mob_data_parity.py);
 * a client that reads these types' packets calls {@code register} itself.
 */
public final class ModMobs {
    static final String NAMESPACE = "kennel";

    private record Mob(String name, EntityType<? extends LivingEntity> template, EntityType.EntityFactory<? extends LivingEntity> factory) {}

    public static void main(String[] args) throws Exception {
        net.minecraft.SharedConstants.tryDetectVersion();
        net.minecraft.server.Bootstrap.bootStrap();
        register();
        net.minecraft.server.Main.main(args);
    }

    /** In the order of their ids, as the registry's own ids follow. */
    static void register() throws Exception {
        List<Mob> mobs = List.of(
            new Mob("cat", EntityTypes.CAT, (type, level) -> new net.minecraft.world.entity.animal.feline.Cat(cast(type), level)),
            new Mob("drowned", EntityTypes.DROWNED, (type, level) -> new net.minecraft.world.entity.monster.zombie.Drowned(cast(type), level)),
            new Mob("parrot", EntityTypes.PARROT, (type, level) -> new net.minecraft.world.entity.animal.parrot.Parrot(cast(type), level)),
            new Mob("skeleton", EntityTypes.SKELETON, (type, level) -> new net.minecraft.world.entity.monster.skeleton.Skeleton(cast(type), level)),
            new Mob("trader", EntityTypes.WANDERING_TRADER,
                (type, level) -> new net.minecraft.world.entity.npc.wanderingtrader.WanderingTrader(cast(type), level)),
            new Mob("villager", EntityTypes.VILLAGER, (type, level) -> new net.minecraft.world.entity.npc.villager.Villager(cast(type), level)),
            new Mob("wolf", EntityTypes.WOLF, (type, level) -> new net.minecraft.world.entity.animal.wolf.Wolf(cast(type), level)),
            new Mob("zombie", EntityTypes.ZOMBIE, (type, level) -> new net.minecraft.world.entity.monster.zombie.Zombie(cast(type), level)));
        // Built-in registries close at bootstrap; a mod loader registers before that.
        Object registry = BuiltInRegistries.ENTITY_TYPE;
        Field frozen = field(MappedRegistry.class, "frozen");
        Field intrusive = field(MappedRegistry.class, "unregisteredIntrusiveHolders");
        frozen.setBoolean(registry, false);
        intrusive.set(registry, new IdentityHashMap<>());
        Map<EntityType<? extends LivingEntity>, AttributeSupplier> attributes = new HashMap<>();
        for (Mob mob : mobs) attributes.put(add(mob), DefaultAttributes.getSupplier(mob.template()));
        intrusive.set(registry, null);
        frozen.setBoolean(registry, true);
        var refresh = MappedRegistry.class.getDeclaredMethod("refreshTagsInHolders");
        refresh.setAccessible(true);
        refresh.invoke(registry);
        addAttributes(attributes);
    }

    private static EntityType<? extends LivingEntity> add(Mob mob) {
        ResourceKey<EntityType<?>> key = ResourceKey.create(Registries.ENTITY_TYPE, Identifier.fromNamespaceAndPath(NAMESPACE, mob.name()));
        EntityType<? extends LivingEntity> type = EntityType.Builder.of(mob.factory(), mob.template().getCategory())
            .sized(mob.template().getWidth(), mob.template().getHeight())
            .clientTrackingRange(mob.template().clientTrackingRange()).updateInterval(mob.template().updateInterval()).build(key);
        return Registry.register(BuiltInRegistries.ENTITY_TYPE, key, type);
    }

    /** The defaults are an immutable map in a final field: a copy with the new types takes its place. */
    @SuppressWarnings({"unchecked", "removal", "deprecation"})
    private static void addAttributes(Map<EntityType<? extends LivingEntity>, AttributeSupplier> added) throws Exception {
        Field suppliers = field(DefaultAttributes.class, "SUPPLIERS");
        var all = new HashMap<>((Map<EntityType<? extends LivingEntity>, AttributeSupplier>) suppliers.get(null));
        all.putAll(added);
        sun.misc.Unsafe unsafe = (sun.misc.Unsafe) field(sun.misc.Unsafe.class, "theUnsafe").get(null);
        unsafe.putObject(unsafe.staticFieldBase(suppliers), unsafe.staticFieldOffset(suppliers), all);
    }

    private static Field field(Class<?> owner, String name) throws Exception {
        Field field = owner.getDeclaredField(name);
        field.setAccessible(true);
        return field;
    }

    @SuppressWarnings("unchecked")
    private static <T extends LivingEntity> EntityType<T> cast(EntityType<?> type) {
        return (EntityType<T>) type;
    }
}
