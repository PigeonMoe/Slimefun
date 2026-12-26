// SPDX-License-Identifier: GPL-3.0-only
package moe.pigeon.horizon.migration;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Comparator;
import java.util.Map;
import org.bukkit.World;
import org.bukkit.configuration.serialization.ConfigurationSerialization;
import org.bukkit.configuration.serialization.SerializableAs;
import org.bukkit.inventory.ItemStack;
import org.yaml.snakeyaml.Yaml;

public final class PaperStorageExporterTest {
    private static final String MODERN = """
            preset: ELECTRIC_FURNACE
            '19':
              ==: org.bukkit.inventory.ItemStack
              schema_version: 1
              id: minecraft:copper_ore
              DataVersion: 5013
              count: 3
            """;

    private PaperStorageExporterTest() {}

    public static void main(String[] args) throws Exception {
        Path root = Files.createTempDirectory("slimefun-paper-export-test-");
        try {
            Path source = Files.createDirectory(root.resolve("source"));
            Path menus = Files.createDirectory(source.resolve("stored-inventories"));
            Path blocks = Files.createDirectories(source.resolve("stored-blocks").resolve("world"));
            Path chunks = Files.createDirectory(source.resolve("stored-chunks"));
            Path players = Files.createDirectory(source.resolve("Players"));
            Path player = players.resolve("341da016f6464030af466e652265fa34.yml");
            String withEnder = """
                    backpacks:
                      '2147483647':
                        size: 54
                        contents:
                          '53':
                            ==: org.bukkit.inventory.ItemStack
                            schema_version: 1
                            id: minecraft:player_head
                            DataVersion: 5013
                            components:
                              minecraft:custom_data: '{PublicBukkitValues:{"slimefun:slimefun_item":"ENDER_BACKPACK"}}'
                    """;
            Files.writeString(player, withEnder);
            Path original = menus.resolve("world;1;72;-10.sfi");
            Files.writeString(original, MODERN);
            Files.writeString(blocks.resolve("0_-1.sfb"), "Paper metadata");
            String oil = "world;Chunk;-1;0: '{\"slimefun-oil\":\"0\"}'\n";
            Files.writeString(chunks.resolve("chunks.sfc"), oil);

            Path output = root.resolve("output");
            Path exported = PaperStorageExporter.exportSnapshot(source, output);
            if (!output.toRealPath().equals(exported)
                    || !MODERN.equals(Files.readString(output.resolve(source.relativize(original))))
                    || !MODERN.equals(Files.readString(original))
                    || !withEnder.equals(Files.readString(output.resolve(source.relativize(player))))
                    || !oil.equals(Files.readString(output.resolve("stored-chunks/chunks.sfc")))
                    || Files.exists(output.resolve("world-environments.yml"))
                    || !"Paper metadata".equals(Files.readString(
                            output.resolve("stored-blocks/world/0_-1.sfb")))) {
                throw new AssertionError("Snapshot export changed source or modern contents.");
            }
            Files.writeString(player, withEnder.replace("2147483647", "2147483648"));
            assertRefused(source, root.resolve("overflowing-backpack-id"));
            Files.writeString(player, "backpacks: {}\n");
            Path withEnvironments = root.resolve("with-environments");
            PaperStorageExporter.exportSnapshot(source, withEnvironments, Map.of(
                    "resource world", World.Environment.NORMAL, "world_nether", World.Environment.NETHER,
                    "world_the_end", World.Environment.THE_END, "on", World.Environment.CUSTOM));
            Object metadata = new Yaml().load(Files.readString(withEnvironments.resolve("world-environments.yml")));
            if (!Map.of("format", 1, "worlds", Map.of("resource world", "NORMAL",
                    "world_nether", "NETHER", "world_the_end", "THE_END", "on", "CUSTOM")).equals(metadata)
                    || Files.exists(source.resolve("world-environments.yml"))
                    || !oil.equals(Files.readString(withEnvironments.resolve("stored-chunks/chunks.sfc")))) {
                throw new AssertionError("World environment metadata did not preserve Paper values and reserves.");
            }
            assertRefused(source, output);
            assertRefused(source, source.resolve("unexpected-nested-output"));

            Path universal = Files.createDirectory(source.resolve("universal-inventories"))
                    .resolve("TEST_SHARED.sfi");
            String noPreset = MODERN.replace("preset: ELECTRIC_FURNACE\n", "");
            Files.writeString(universal, noPreset);
            Path rejectedUniversal = root.resolve("rejected-universal");
            assertRefused(source, rejectedUniversal);
            if (Files.exists(rejectedUniversal) || !noPreset.equals(Files.readString(universal))) {
                throw new AssertionError("A universal menu without a preset published output or changed its source.");
            }
            Files.delete(universal);

            Path duplicate = menus.resolve("world;2;72;-10.sfi");
            Files.writeString(duplicate, MODERN.replace("ELECTRIC_FURNACE", "[ELECTRIC_FURNACE]"));
            Path rejectedPreset = root.resolve("rejected-preset");
            assertRefused(source, rejectedPreset);
            if (Files.exists(rejectedPreset)) {
                throw new AssertionError("A malformed positional preset published output.");
            }
            String malformed = MODERN + "'19':\n";
            Files.writeString(duplicate, malformed);
            Path rejected = root.resolve("rejected");
            assertRefused(source, rejected);
            if (Files.exists(rejected) || !malformed.equals(Files.readString(duplicate))) {
                throw new AssertionError("An invalid snapshot published output or altered source.");
            }
            try (var children = Files.list(root)) {
                if (children.anyMatch(path -> path.getFileName().toString().startsWith(".paper-storage-export-"))) {
                    throw new AssertionError("An invalid snapshot left partial staging output.");
                }
            }
            verifyLegacyNormalization(root);
        } finally {
            try (var paths = Files.walk(root)) {
                for (Path path : paths.sorted(Comparator.reverseOrder()).toList()) {
                    Files.delete(path);
                }
            }
        }
    }

    private static void verifyLegacyNormalization(Path root) throws Exception {
        String alias = "org.bukkit.inventory.ItemStack";
        ConfigurationSerialization.registerClass(LegacyStack.class, alias);
        try {
            String legacy = """
                    preset: ELECTRIC_FURNACE
                    '19':
                      ==: org.bukkit.inventory.ItemStack
                      type: STONE
                      amount: 4
                    """;
            String normalized = PaperStorageExporter.normalize(legacy, false);
            if (!normalized.contains("schema_version: 1")
                    || !normalized.contains("id: minecraft:stone")
                    || !normalized.contains("count: 4")
                    || !normalized.contains("plugin_byte:1b")
                    || !normalized.equals(PaperStorageExporter.normalize(normalized, false))) {
                throw new AssertionError("The decoded legacy slot was not exported as components.");
            }
            String profile = """
                    researches:
                      '6': true
                    backpacks:
                      '3':
                        size: 18
                        contents:
                          '17':
                            ==: org.bukkit.inventory.ItemStack
                            type: STONE
                            amount: 4
                    """;
            String exportedProfile = PaperStorageExporter.normalizePlayer(profile);
            if (!exportedProfile.contains("schema_version: 1")
                    || !exportedProfile.contains("researches:")
                    || !exportedProfile.contains("count: 4")
                    || !exportedProfile.equals(PaperStorageExporter.normalizePlayer(exportedProfile))) {
                throw new AssertionError("The backpack slot and sibling profile data changed.");
            }

            String numeric = profile.replace("'3'", "3").replace("'17'", "17");
            Map<?, ?> converted = new Yaml().load(PaperStorageExporter.normalizePlayer(numeric));
            Map<?, ?> machine = new Yaml().load(PaperStorageExporter.normalize(legacy.replace("'19'", "19"), false));
            Map<?, ?> bag = (Map<?, ?>) ((Map<?, ?>) converted.get("backpacks")).get(3);
            if (!((Map<?, ?>) bag.get("contents")).containsKey(17)
                    || !Map.of("6", true).equals(converted.get("researches"))
                    || !machine.containsKey(19)) {
                throw new AssertionError("Canonical decimal keys changed during legacy conversion.");
            }
            String notes = "other-plugin: {contents: {foo: bar}, size: unknown}\n";
            if (!notes.equals(PaperStorageExporter.normalizePlayer(notes))) {
                throw new AssertionError("An unrelated player section changed.");
            }

            // These keys would parse as 19, 3 and 17 before re-serializing the old stack.
            Path source = Files.createDirectory(root.resolve("ambiguous-source"));
            Path menu = Files.createDirectory(source.resolve("stored-inventories")).resolve("world;1;2;3.sfi");
            Path shared = Files.createDirectory(source.resolve("universal-inventories")).resolve("SHARED.sfi");
            Path player = Files.createDirectory(source.resolve("Players")).resolve("341da016f6464030af466e652265fa34.yml");
            Path rejected = root.resolve("ambiguous-output");
            rejectNumber(source, rejected, menu, legacy.replace("'19'", "023"));
            rejectNumber(source, rejected, shared, legacy.replace("'19'", "0x13"));
            rejectNumber(source, rejected, player, profile.replace("'3'", "03"));
            rejectNumber(source, rejected, player, profile.replace("'17'", "021"));
            rejectNumber(source, rejected, player, profile.replace("'17'", "+17"));
            rejectNumber(source, rejected, player, profile.replace("'17'", "'021'"));
            rejectNumber(source, rejected, menu, legacy + "19: null\n");
            rejectNumber(source, rejected, menu, legacy + "<<: {024: null}\n");
            rejectNumber(source, rejected, player, profile.replace("contents:", "contents:\n      <<: {011: null}"));
        } finally {
            ConfigurationSerialization.registerClass(ItemStack.class, alias);
        }
    }

    private static void rejectNumber(Path source, Path output, Path file, String text) throws IOException {
        Files.writeString(file, text);
        assertRefused(source, output);
        if (Files.exists(output) || !text.equals(Files.readString(file))) {
            throw new AssertionError("An ambiguous number changed the source or published output.");
        }
        try (var children = Files.list(output.getParent())) {
            if (children.anyMatch(path -> path.getFileName().toString().startsWith(".paper-storage-export-"))) {
                throw new AssertionError("An ambiguous number left partial staging output.");
            }
        }
        Files.delete(file);
    }

    // Fixture for Bukkit's old-item deserializer. The real server delegate is
    // exercised on Paper, where it upgrades items through Minecraft's registry.
    @SerializableAs("org.bukkit.inventory.ItemStack")
    public static final class LegacyStack extends ItemStack {
        private final int count;

        private LegacyStack(int count) {
            this.count = count;
        }

        public static LegacyStack deserialize(Map<String, Object> data) {
            if (!"STONE".equals(data.get("type")) || !(data.get("amount") instanceof Integer count)) {
                throw new IllegalArgumentException("Malformed legacy test stack.");
            }
            return new LegacyStack(count);
        }

        @Override
        public Map<String, Object> serialize() {
            return Map.of("schema_version", 1, "id", "minecraft:stone", "DataVersion", 5013,
                    "count", count, "components", Map.of("minecraft:custom_data", "{plugin_byte:1b}"));
        }
    }

    private static void assertRefused(Path source, Path output) throws IOException {
        try {
            PaperStorageExporter.exportSnapshot(source, output);
        } catch (IOException expected) {
            return;
        }
        throw new AssertionError("Unexpectedly exported to " + output);
    }
}
