import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.regex.Pattern;
import java.util.regex.PatternSyntaxException;

/** For each line `pattern U+0001 name U+0001 name ...`: `1` or `0` for each name `find()` takes, `E` for a pattern refused, `T` for one that takes too long. */
public final class PatternFuzz {
    private static long end;

    private record Name(String text) implements CharSequence {
        @Override public char charAt(int index) {
            if (System.nanoTime() > end) throw new IllegalStateException();
            return text.charAt(index);
        }
        @Override public int length() { return text.length(); }
        @Override public CharSequence subSequence(int from, int to) { return new Name(text.substring(from, to)); }
        @Override public String toString() { return text; }
    }

    private static String answers(String[] line) {
        Pattern pattern;
        try {
            pattern = Pattern.compile(line[0]);
        } catch (PatternSyntaxException e) {
            return "E";
        }
        end = System.nanoTime() + 300_000_000L;
        StringBuilder found = new StringBuilder();
        try {
            for (int i = 1; i < line.length; i++) found.append(pattern.matcher(new Name(line[i])).find() ? '1' : '0');
        } catch (IllegalStateException e) {
            return "T";
        }
        return found.toString();
    }

    public static void main(String[] args) throws Exception {
        StringBuilder out = new StringBuilder();
        for (String line : Files.readString(Path.of(args[0]), StandardCharsets.UTF_8).split("\n")) {
            out.append(answers(line.split("\u0001", -1))).append('\n');
        }
        Files.writeString(Path.of(args[1]), out);
    }
}
