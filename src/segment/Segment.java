import edu.stanford.nlp.ie.crf.CRFClassifier;
import edu.stanford.nlp.ling.CoreLabel;
import edu.stanford.nlp.ling.Word;
import edu.stanford.nlp.process.WordToSentenceProcessor;
import edu.stanford.nlp.util.StringUtils;

import java.io.*;
import java.util.*;
import java.util.concurrent.*;
import static java.nio.charset.StandardCharsets.UTF_8;

// One nonempty prose block in, one JSON array of tokenized sentences out.
// Share a single CTB model and limit pending work while preserving input order.
class Segment {
    private final CRFClassifier<CoreLabel> model;
    private final WordToSentenceProcessor<Word> splitter = new WordToSentenceProcessor<>();

    Segment() throws Exception {
        String root = "edu/stanford/nlp/models/segmenter/chinese";
        Properties options = new Properties();
        options.setProperty("sighanCorporaDict", root);
        options.setProperty("serDictionary", root + "/dict-chris6.ser.gz");
        options.setProperty("sighanPostProcessing", "true");
        model = CRFClassifier.getClassifier(root + "/ctb.gz", options);
        model.segmentString("中文。"); // initialize shared dictionaries before starting workers
    }

    private String segment(String text) {
        var result = new StringJoiner(",", "[", "]\n");
        var tokens = new ArrayList<Word>();
        // The SIGHAN postprocessor reserves U+1924 as an internal space marker.
        // Keep real occurrences as tokens instead of losing them to that substitution.
        for (int start = 0; start < text.length();) {
            int marker = text.indexOf('\u1924', start);
            int end = marker < 0 ? text.length() : marker;
            if (end > start) {
                for (String word : model.segmentString(text.substring(start, end))) {
                    if (!word.isEmpty()) tokens.add(new Word(word));
                }
            }
            if (marker < 0) break;
            tokens.add(new Word("\u1924"));
            start = marker + 1;
        }
        for (var sentence : splitter.process(tokens)) {
            var words = new StringJoiner(",", "[", "]");
            for (Word word : sentence) {
                words.add("\"" + StringUtils.escapeJsonString(word.word()) + "\"");
            }
            result.add(words.toString());
        }
        return result.toString();
    }

    public static void main(String[] args) throws Exception {
        var segmenter = new Segment();
        int threads = Math.max(1, Math.min(12, Runtime.getRuntime().availableProcessors() - 1));
        var pool = Executors.newFixedThreadPool(threads);
        var pending = new ArrayDeque<Future<String>>();
        try (var in = new BufferedReader(new InputStreamReader(System.in, UTF_8));
             var out = new BufferedWriter(new OutputStreamWriter(System.out, UTF_8))) {
            for (String line; (line = in.readLine()) != null;) {
                String block = line;
                pending.add(pool.submit(() -> segmenter.segment(block)));
                if (pending.size() >= threads * 32) {
                    out.write(pending.remove().get());
                    if (System.out.checkError()) throw new IOException("output pipe closed");
                }
            }
            while (!pending.isEmpty()) out.write(pending.remove().get());
        } finally {
            pool.shutdownNow();
        }
    }
}
