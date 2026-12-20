import { pinyin } from 'pinyin-pro';

export interface SearchableIndex {
  raw: string;
  lower: string;
  pinyinFull: string;
  pinyinInitials: string;
}

const indexCache = new Map<string, SearchableIndex>();

export function buildSearchIndex(text: string): SearchableIndex {
  const cached = indexCache.get(text);
  if (cached) return cached;

  const lower = text.toLowerCase();
  const hasCjk = /[\u4e00-\u9fff]/.test(text);
  const pinyinFull = hasCjk
    ? pinyin(text, { toneType: 'none', type: 'array' }).join('').toLowerCase()
    : lower;
  const pinyinInitials = hasCjk
    ? pinyin(text, { pattern: 'first', toneType: 'none', type: 'array' }).join('').toLowerCase()
    : lower
        .split(/[\s\-_./]+/)
        .map((w) => w[0] ?? '')
        .join('');

  const entry: SearchableIndex = { raw: text, lower, pinyinFull, pinyinInitials };
  if (indexCache.size > 4000) {
    indexCache.clear();
  }
  indexCache.set(text, entry);
  return entry;
}

/**
 * Returns a positive match score (higher is better) or 0 if no match.
 * Supports exact, prefix, substring, subsequence fuzzy, and Chinese Pinyin full/initials.
 */
export function scoreTextMatch(query: string, target: string, extraKeywords = ''): number {
  const q = query.trim().toLowerCase();
  if (!q) return 0;

  const idx = buildSearchIndex(target);
  const combinedExtra = extraKeywords ? buildSearchIndex(extraKeywords) : null;

  const candidates: Array<{ str: string; weight: number }> = [
    { str: idx.lower, weight: 1.0 },
    { str: idx.pinyinInitials, weight: 0.92 },
    { str: idx.pinyinFull, weight: 0.88 },
  ];

  if (combinedExtra) {
    candidates.push(
      { str: combinedExtra.lower, weight: 0.82 },
      { str: combinedExtra.pinyinInitials, weight: 0.78 },
      { str: combinedExtra.pinyinFull, weight: 0.75 },
    );
  }

  let best = 0;
  for (const { str, weight } of candidates) {
    if (!str) continue;
    let s = 0;
    if (str === q) {
      s = 120;
    } else if (str.startsWith(q)) {
      s = 95 + Math.min(15, (q.length / Math.max(str.length, 1)) * 15);
    } else {
      const pos = str.indexOf(q);
      if (pos >= 0) {
        s = 72 + Math.max(0, 15 - pos);
      } else {
        const sub = fuzzySubsequenceScore(q, str);
        if (sub > 0) {
          s = 35 + sub;
        }
      }
    }
    const weighted = s * weight;
    if (weighted > best) best = weighted;
  }

  return best;
}

function fuzzySubsequenceScore(query: string, text: string): number {
  let qi = 0;
  let consecutive = 0;
  let maxConsecutive = 0;
  let firstIdx = -1;

  for (let ti = 0; ti < text.length && qi < query.length; ti++) {
    if (text[ti] === query[qi]) {
      if (firstIdx === -1) firstIdx = ti;
      qi++;
      consecutive++;
      if (consecutive > maxConsecutive) maxConsecutive = consecutive;
    } else {
      consecutive = 0;
    }
  }
  if (qi < query.length) return 0;
  const density = query.length / Math.max(text.length, 1);
  return Math.min(30, maxConsecutive * 5 + density * 15 - Math.min(10, firstIdx * 0.5));
}

/**
 * Computes a frecency boost from launch count and last used timestamp.
 */
export function computeFrecencyBoost(launchCount: number, lastUsedAtMs: number, nowMs = Date.now()): number {
  if (launchCount <= 0) return 0;
  const ageHours = Math.max(0, (nowMs - lastUsedAtMs) / (1000 * 60 * 60));
  const recencyMultiplier =
    ageHours < 4 ? 2.0 : ageHours < 24 ? 1.5 : ageHours < 168 ? 1.15 : 0.85;
  return Math.min(45, Math.log2(launchCount + 1) * 10 * recencyMultiplier);
}
