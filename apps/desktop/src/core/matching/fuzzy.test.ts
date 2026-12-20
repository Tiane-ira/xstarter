import { describe, expect, it } from 'vitest';
import { computeFrecencyBoost, scoreTextMatch } from './fuzzy';

describe('fuzzy & Chinese Pinyin matching', () => {
  it('matches Chinese app names by full Pinyin and initials', () => {
    expect(scoreTextMatch('wx', '微信')).toBeGreaterThan(80);
    expect(scoreTextMatch('weixin', '微信')).toBeGreaterThan(80);
    expect(scoreTextMatch('jsq', '计算器')).toBeGreaterThan(80);
  });

  it('matches English names by exact, prefix, and subsequence', () => {
    const exact = scoreTextMatch('vscode', 'VSCode');
    const prefix = scoreTextMatch('vsc', 'VSCode');
    const subseq = scoreTextMatch('vcd', 'VSCode');
    expect(exact).toBeGreaterThan(prefix);
    expect(prefix).toBeGreaterThan(subseq);
    expect(subseq).toBeGreaterThan(0);
  });

  it('gives higher frecency boost to more frequent and recent launches', () => {
    const now = Date.now();
    const recent = computeFrecencyBoost(10, now - 1000 * 60 * 10, now);
    const old = computeFrecencyBoost(10, now - 1000 * 60 * 60 * 24 * 30, now);
    expect(recent).toBeGreaterThan(old);
  });
});
