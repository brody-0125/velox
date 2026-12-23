import java.nio.file.Files;
import java.nio.file.Path;
import fixture.ObservationOuterClass.Observation;
import fixture.ObservationOuterClass.Variant;

public final class NewReader {
    public static void main(String[] args) throws Exception {
        Path input = Path.of(args[1]);
        if (args[0].equals("write")) {
            Files.createDirectories(input);
            Files.write(input.resolve("new.pb"), Observation.newBuilder().setAvailable(false).setCount(-1L)
                .setQualityValue(77).setNote("future").build().toByteArray());
            Files.write(input.resolve("variant.pb"), Variant.newBuilder().setFutureLabel("future").build().toByteArray());
        } else if (args[0].equals("read")) {
            Observation newer = Observation.parseFrom(Files.readAllBytes(input.resolve("old.pb")));
            System.out.printf("{\"old_to_new\":%b}%n", newer.hasAvailable() && !newer.getAvailable() && !newer.hasNote());
        } else if (args[0].equals("inspect")) {
            Observation newer = Observation.parseFrom(Files.readAllBytes(input.resolve("new.pb")));
            Variant variant = Variant.parseFrom(Files.readAllBytes(input.resolve("variant.pb")));
            System.out.printf("{\"new_field_survives_binary_relay\":%b,\"unknown_enum_survives_binary_relay\":%b,\"new_variant_survives_binary_relay\":%b}%n",
                newer.hasNote() && newer.getNote().equals("future"),
                newer.hasQuality() && newer.getQualityValue() == 77,
                variant.getObservedCase() == Variant.ObservedCase.FUTURE_LABEL && variant.getFutureLabel().equals("future"));
        } else {
            throw new IllegalArgumentException("unknown mode");
        }
    }
}
