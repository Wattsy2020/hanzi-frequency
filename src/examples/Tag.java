import edu.stanford.nlp.ling.Word;
import edu.stanford.nlp.tagger.maxent.MaxentTagger;
import java.io.*;
import java.util.*;
import java.util.stream.Collectors;
import static java.nio.charset.StandardCharsets.UTF_8;

// A request is the target word followed by the original tokens, all tab-separated.
// Preserve the segmentation and the order of requests within each batch.
class Tag {
    private static boolean isName(MaxentTagger model, String request) {
        String[] fields = request.split("\t", -1);
        var words = Arrays.stream(fields).skip(1).map(Word::new).collect(Collectors.toList());
        var tagged = model.tagSentence(words);
        // A repeated word can illustrate an ordinary use even if another use is a name.
        return tagged.stream().filter(t -> t.word().equals(fields[0]))
            .allMatch(t -> t.tag().equals("NR"));
    }

    public static void main(String[] args) throws Exception {
        var model = new MaxentTagger("edu/stanford/nlp/models/pos-tagger/chinese-distsim.tagger");
        try (var in = new BufferedReader(new InputStreamReader(System.in, UTF_8))) {
            var batch = new ArrayList<String>();
            for (String line; (line = in.readLine()) != null;) {
                if (!line.isEmpty()) {
                    batch.add(line);
                } else {
                    String tags = batch.parallelStream().map(s -> isName(model, s) ? "N" : "O")
                        .collect(Collectors.joining());
                    System.out.println(tags);
                    if (System.out.checkError()) throw new IOException("output pipe closed");
                    batch.clear();
                }
            }
        }
    }
}
