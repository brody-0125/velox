import java.nio.file.Files;
import java.nio.file.Path;
import fixture.ObservationOuterClass.Observation;
import fixture.ObservationOuterClass.Variant;

public final class OldReader {
    public static void main(String[] args) throws Exception {
        Path input = Path.of(args[1]), output = Path.of(args[2]);
        if (args[0].equals("write")) {
            Files.createDirectories(output);
            Files.write(output.resolve("old.pb"), Observation.newBuilder().setAvailable(false).build().toByteArray());
            Files.write(output.resolve("missing.pb"), Observation.getDefaultInstance().toByteArray());
            long[] counts = {0L, (1L << 53) + 1L, -1L};
            for (int i = 0; i < counts.length; i++) {
                Files.write(output.resolve("counter" + i + ".pb"), Observation.newBuilder().setCount(counts[i]).build().toByteArray());
            }
            return;
        }
        if (!args[0].equals("read")) throw new IllegalArgumentException("unknown mode");
        Files.createDirectories(output);
        Observation missing = Observation.parseFrom(Files.readAllBytes(input.resolve("missing.pb")));
        Observation explicit = Observation.parseFrom(Files.readAllBytes(input.resolve("old.pb")));
        Observation direct = Observation.parseFrom(Files.readAllBytes(input.resolve("new.pb")));
        Variant variant = Variant.parseFrom(Files.readAllBytes(input.resolve("variant.pb")));
        long[] counts = {0L, (1L << 53) + 1L, -1L};
        boolean exact = true;
        for (int i = 0; i < counts.length; i++) {
            Observation value = Observation.parseFrom(Files.readAllBytes(input.resolve("counter" + i + ".pb")));
            exact &= value.hasCount() && value.getCount() == counts[i];
        }
        Files.write(output.resolve("new.pb"), direct.toByteArray());
        Files.write(output.resolve("variant.pb"), variant.toByteArray());
        System.out.printf("{\"missing_vs_false\":%b,\"uint64_roundtrip\":%b,\"unknown_enum_old_numeric\":%d,\"old_terminal_known_fields\":%b,\"new_variant_old_no_known_alternative\":%b}%n",
            !missing.hasAvailable() && explicit.hasAvailable() && !explicit.getAvailable(),
            exact, direct.getQualityValue(), direct.hasAvailable() && !direct.getAvailable()
            && direct.hasCount() && direct.getCount() == -1L,
            variant.getObservedCase() == Variant.ObservedCase.OBSERVED_NOT_SET);
    }
}
