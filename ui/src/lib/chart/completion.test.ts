import assert from 'node:assert/strict';
import { it } from 'node:test';
import { QUICK_LINE_VOCABULARY, completeWord } from './quickLine.ts';

it('completes amalgam at the caret and preserves the rest of the line', () => {
  assert.deepEqual(completeWord('e 14 mo amal gold', 12), { text: 'e 14 mo amalgam gold', caret: 15 });
  assert.deepEqual(completeWord('amal', 2), { text: 'amalgam', caret: 7 });
});

it('leaves blank unknown and ambiguous words unchanged', () => {
  for (const text of ['', '14 ', 'nonsense', 'por']) assert.equal(completeWord(text, text.length), null);
});


it('completes material reason region and procedure words from the parser vocabulary', () => {
  for (const [prefix, word] of [['cong', 'congenital'], ['high-n', 'high-noble'], ['upp', 'upper'], ['rootc', 'rootcanal'], ['scali', 'scaling'], ['gol', 'gold']]) {
    assert.deepEqual(completeWord(prefix, prefix.length), { text: word, caret: word.length });
  }
});

it('completes every parser vocabulary word from its shortest unique prefix', () => {
  let checked = 0;
  for (const word of QUICK_LINE_VOCABULARY) {
    for (let length = 1; length < word.length; length += 1) {
      const prefix = word.slice(0, length);
      const candidates = QUICK_LINE_VOCABULARY.filter((other) => other.startsWith(prefix));
      if (candidates.length !== 1) continue;
      assert.deepEqual(completeWord(prefix, prefix.length), { text: word, caret: word.length }, prefix);
      checked += 1;
      break;
    }
  }
  assert.ok(checked > 20, `only ${checked} words have a unique shorter prefix`);
});
