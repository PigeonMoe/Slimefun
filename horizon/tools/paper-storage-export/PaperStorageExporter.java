// SPDX-License-Identifier: GPL-3.0-only
package moe.pigeon.horizon.migration;

import io.github.thebusybiscuit.slimefun4.core.services.sync.PaperSyncedProfiles;
import java.io.IOException;
import java.io.StringReader;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.util.Comparator;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.regex.Pattern;
import org.bukkit.World;
import org.bukkit.command.Command;
import org.bukkit.command.CommandSender;
import org.bukkit.command.ConsoleCommandSender;
import org.bukkit.inventory.ItemStack;
import org.bukkit.plugin.java.JavaPlugin;
import org.yaml.snakeyaml.LoaderOptions;
import org.yaml.snakeyaml.Yaml;
import org.yaml.snakeyaml.constructor.SafeConstructor;
import org.yaml.snakeyaml.nodes.MappingNode;
import org.yaml.snakeyaml.nodes.Node;
import org.yaml.snakeyaml.nodes.ScalarNode;
import org.yaml.snakeyaml.nodes.Tag;

public final class PaperStorageExporter extends JavaPlugin {
    private static final String ITEM_CLASS = "org.bukkit.inventory.ItemStack";
    private static final String WORLD_ENVIRONMENTS = "world-environments.yml";
    private static final Pattern BACKPACK_ID = Pattern.compile("0|[1-9][0-9]{0,9}");
    private static final Pattern SLOT = Pattern.compile("0|[1-9]|[1-4][0-9]|5[0-3]");

    @Override
    public boolean onCommand(CommandSender sender, Command command, String label, String[] args) {
        if (!(sender instanceof ConsoleCommandSender)) {
            sender.sendMessage("Use the local Paper server console to export a storage snapshot.");
            return true;
        }
        if (args.length != 2) {
            return false;
        }
        try {
            Path source = Path.of(args[0]);
            Path destination = Path.of(args[1]);
            Path output = command.getName().equals("sf-export-synced-profiles")
                    ? exportSyncedProfiles(source, destination)
                    : exportSnapshot(source, destination, loadedWorldEnvironments());
            sender.sendMessage("Exported the Slimefun snapshot to " + output);
        } catch (IOException | RuntimeException failure) {
            sender.sendMessage("Could not export the Slimefun snapshot. " + failure.getMessage());
        }
        return true;
    }

    private Map<String, World.Environment> loadedWorldEnvironments() {
        Map<String, World.Environment> environments = new LinkedHashMap<>();
        for (World world : getServer().getWorlds()) {
            environments.put(world.getName(), world.getEnvironment());
        }
        return environments;
    }

    static Path exportSnapshot(Path sourcePath, Path outputPath) throws IOException {
        return exportSnapshot(sourcePath, outputPath, Map.of());
    }

    static Path exportSnapshot(Path sourcePath, Path outputPath, Map<String, World.Environment> environments)
            throws IOException {
        return stageSnapshot(sourcePath, outputPath, (source, stage) -> {
            if (!Files.isDirectory(source.resolve("stored-blocks"))
                    && !Files.isDirectory(source.resolve("stored-inventories"))
                    && !Files.isDirectory(source.resolve("universal-inventories"))
                    && !Files.isDirectory(source.resolve("stored-chunks"))
                    && !Files.isDirectory(source.resolve("Players"))) {
                throw new IOException("The snapshot must include a Slimefun storage directory.");
            }
            copyDirectory(source, stage, "stored-blocks");
            copyDirectory(source, stage, "stored-inventories");
            copyDirectory(source, stage, "stored-chunks");
            copyDirectory(source, stage, "universal-inventories");
            copyDirectory(source, stage, "Players");
            if (!environments.isEmpty()) {
                Map<String, String> worlds = new TreeMap<>();
                environments.forEach((name, environment) -> worlds.put(name, environment.name()));
                Map<String, Object> metadata = new LinkedHashMap<>();
                metadata.put("format", 1);
                metadata.put("worlds", worlds);
                Files.writeString(stage.resolve(WORLD_ENVIRONMENTS), new Yaml().dump(metadata));
            }
        });
    }

    static Path exportSyncedProfiles(Path sourcePath, Path outputPath) throws IOException {
        return stageSnapshot(sourcePath, outputPath, PaperSyncedProfiles::exportRows);
    }

    private interface SnapshotWriter {
        void write(Path source, Path stage) throws IOException;
    }

    private static Path stageSnapshot(Path sourcePath, Path outputPath, SnapshotWriter writer) throws IOException {
        Path source = sourcePath.toRealPath();
        Path absolute = outputPath.toAbsolutePath().normalize();
        if (absolute.getParent() == null) {
            throw new IOException("Choose a new output directory below an existing parent.");
        }
        Path parent = absolute.getParent().toRealPath();
        Path output = parent.resolve(absolute.getFileName());
        if (output.startsWith(source) || source.startsWith(output)) {
            throw new IOException("Choose a separate directory for the exported snapshot.");
        }
        if (Files.exists(output, LinkOption.NOFOLLOW_LINKS)) {
            throw new IOException("Output already exists: " + output);
        }
        Path stage = Files.createTempDirectory(parent, ".paper-storage-export-");
        try {
            writer.write(source, stage);
            return Files.move(stage, output);
        } finally {
            if (Files.exists(stage)) {
                try (var paths = Files.walk(stage)) {
                    for (Path path : paths.sorted(Comparator.reverseOrder()).toList()) {
                        Files.delete(path);
                    }
                }
            }
        }
    }

    private static void copyDirectory(Path root, Path stage, String directory)
            throws IOException {
        Path source = root.resolve(directory);
        if (!Files.exists(source, LinkOption.NOFOLLOW_LINKS)) {
            return;
        }
        try (var paths = Files.walk(source)) {
            for (Path from : paths.sorted().toList()) {
                Path relative = root.relativize(from);
                Path to = stage.resolve(relative);
                if (Files.isDirectory(from, LinkOption.NOFOLLOW_LINKS)) {
                    Files.createDirectory(to);
                } else if (!Files.isRegularFile(from, LinkOption.NOFOLLOW_LINKS)) {
                    throw new IOException("Unsupported snapshot path: " + relative);
                } else {
                    String name = from.getFileName().toString();
                    try {
                        if (directory.endsWith("-inventories") && name.endsWith(".sfi")) {
                            boolean requirePreset = directory.equals("universal-inventories");
                            Files.writeString(to, normalize(Files.readString(from), requirePreset));
                        } else if (directory.equals("Players") && name.matches(
                                "([0-9a-fA-F]{32}|[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})\\.yml")) {
                            Files.writeString(to, normalizePlayer(Files.readString(from)));
                        } else {
                            Files.copy(from, to);
                        }
                    } catch (Exception failure) {
                        throw new IOException(relative + " could not be exported. "
                                + failure.getMessage(), failure);
                    }
                }
            }
        }
    }

    static String normalize(String input, boolean requirePreset) throws Exception {
        Map<?, ?> document = readDocument(input, Section.MENU);
        // Paper positional menus can get their preset from the registered block.
        // Preserve an absent key so Horizon can perform the same identity check.
        if ((requirePreset || document.containsKey("preset"))
                && (!(document.get("preset") instanceof String preset) || preset.isBlank())) {
            throw new IOException("The inventory has no valid Slimefun preset.");
        }
        Map<?, ?> normalized = normalizeSlots(document, 54, "", true);
        return normalized == document ? input : new Yaml().dump(normalized);
    }

    static String normalizePlayer(String input) throws Exception {
        Map<?, ?> document = readDocument(input, Section.PLAYER);
        Object raw = document.get("backpacks");
        if (raw == null) {
            return input;
        }
        if (!(raw instanceof Map<?, ?> backpacks)) {
            throw new IOException("The player's backpacks must be a mapping.");
        }
        Map<Object, Object> updated = new LinkedHashMap<>(backpacks);
        boolean changed = false;
        Set<String> seen = new HashSet<>();
        for (var entry : backpacks.entrySet()) {
            String id = String.valueOf(entry.getKey());
            // Both PlayerProfile and SFP1 use a non-negative Java int.
            if (!BACKPACK_ID.matcher(id).matches() || Long.parseLong(id) > Integer.MAX_VALUE || !seen.add(id)
                    || !(entry.getValue() instanceof Map<?, ?> data)
                    || !(data.get("size") instanceof Integer size)
                    || size < 9 || size > 54 || size % 9 != 0) {
                throw new IOException("Invalid backpack record " + id);
            }
            Object contents = data.get("contents");
            if (contents == null) {
                continue;
            }
            if (!(contents instanceof Map<?, ?> inventory)) {
                throw new IOException("Invalid contents for backpack " + id);
            }
            Map<?, ?> normalized = normalizeSlots(inventory, size, "backpacks." + id + ".contents.", false);
            if (normalized != inventory) {
                Map<Object, Object> pack = new LinkedHashMap<>(data);
                pack.put("contents", normalized);
                updated.put(entry.getKey(), pack);
                changed = true;
            }
        }
        if (!changed) {
            return input;
        }
        Map<Object, Object> profile = new LinkedHashMap<>(document);
        profile.put("backpacks", updated);
        return new Yaml().dump(profile);
    }

    private enum Section { MENU, PLAYER, BACKPACKS, BACKPACK, CONTENTS }

    // A legacy item causes the whole file to be reserialized. Check the original
    // keys before YAML 1.1 can rewrite e.g. slot 023 as 19 in the exported copy.
    private static void checkSourceKeys(Node node, Section section) throws IOException {
        if (!(node instanceof MappingNode mapping)) {
            return; // The decoded document is still checked for types and bounds.
        }
        for (var pair : mapping.getValue()) {
            // A YAML merge can inject numbered fields after this check.
            if (!(pair.getKeyNode() instanceof ScalarNode key) || Tag.MERGE.equals(key.getTag())) {
                throw new IOException("Expected a direct storage key in " + section);
            }
            String name = key.getValue();
            switch (section) {
                case PLAYER -> {
                    if (name.equals("backpacks")) {
                        checkSourceKeys(pair.getValueNode(), Section.BACKPACKS);
                    }
                }
                case BACKPACKS -> {
                    if (!BACKPACK_ID.matcher(name).matches()) {
                        throw new IOException("Invalid backpack ID " + name);
                    }
                    checkSourceKeys(pair.getValueNode(), Section.BACKPACK);
                }
                case BACKPACK -> {
                    if (name.equals("contents")) {
                        checkSourceKeys(pair.getValueNode(), Section.CONTENTS);
                    }
                }
                case MENU, CONTENTS -> {
                    if (!(section == Section.MENU && name.equals("preset")) && !SLOT.matcher(name).matches()) {
                        throw new IOException("Invalid Paper item slot " + name);
                    }
                }
            }
        }
    }

    private static final class StorageConstructor extends SafeConstructor {
        StorageConstructor(LoaderOptions options) {
            super(options);
        }

        Object read(String input, Section section) throws IOException {
            Node root = new Yaml(this).compose(new StringReader(input));
            if (root == null) {
                return null;
            }
            checkSourceKeys(root, section);
            return constructDocument(root);
        }
    }

    private static Map<?, ?> readDocument(String input, Section section) throws IOException {
        LoaderOptions options = new LoaderOptions();
        options.setAllowDuplicateKeys(false);
        options.setCodePointLimit(64 << 20);
        options.setNestingDepthLimit(100);
        Object parsed = new StorageConstructor(options).read(input, section);
        if (parsed == null) {
            return Map.of();
        }
        if (!(parsed instanceof Map<?, ?> data)) {
            throw new IOException("The storage file must be a YAML mapping.");
        }
        return data;
    }

    private static Map<?, ?> normalizeSlots(Map<?, ?> data, int size, String prefix, boolean isMenu)
            throws Exception {
        Map<Object, Object> normalized = new LinkedHashMap<>(data);
        boolean changed = false;
        Set<String> seen = new HashSet<>();
        for (var entry : data.entrySet()) {
            String key = String.valueOf(entry.getKey());
            if (isMenu && key.equals("preset")) {
                continue;
            }
            if (!SLOT.matcher(key).matches()
                    || Integer.parseInt(key) >= size || !seen.add(key)) {
                throw new IOException("Invalid or repeated Paper item slot " + key);
            }
            Object value = entry.getValue();
            if (value == null) {
                continue;
            }
            if (!(value instanceof Map<?, ?> item) || !ITEM_CLASS.equals(item.get("=="))) {
                throw new IOException("Slot " + key + " is not a serialized Bukkit ItemStack.");
            }
            if (Integer.valueOf(1).equals(item.get("schema_version"))) {
                continue;
            }
            try {
                normalized.put(entry.getKey(), PaperLegacyItem.normalize(item));
                changed = true;
            } catch (Exception failure) {
                throw new IOException("Could not export item slot " + prefix + key + ". "
                        + failure.getMessage(), failure);
            }
        }
        return changed ? normalized : data;
    }
}
