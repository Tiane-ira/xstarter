export interface CalcResult {
  expression: string;
  formatted: string;
  detail: string;
}

const LENGTH_UNITS: Record<string, number> = {
  mm: 0.001,
  cm: 0.01,
  m: 1,
  km: 1000,
  in: 0.0254,
  ft: 0.3048,
  yd: 0.9144,
  mi: 1609.344,
};

const WEIGHT_UNITS: Record<string, number> = {
  mg: 0.001,
  g: 1,
  kg: 1000,
  t: 1_000_000,
  oz: 28.349523125,
  lb: 453.59237,
};

const DATA_UNITS: Record<string, number> = {
  b: 1,
  kb: 1024,
  mb: 1024 ** 2,
  gb: 1024 ** 3,
  tb: 1024 ** 4,
};

export function evaluateCalculator(raw: string): CalcResult | null {
  const input = raw.trim();
  if (!input || input.length > 200) return null;

  // 1. Radix conversion: e.g. "255 to hex", "0xff to bin", "0b1010 to dec"
  const radixMatch = input.match(/^((?:0x[0-9a-f]+|0b[01]+|0o[0-7]+|\d+))\s+(?:to|in|->)\s+(hex|bin|oct|dec)$/i);
  if (radixMatch) {
    const val = parseIntegerLiteral(radixMatch[1]);
    if (val === null || !Number.isSafeInteger(val)) return null;
    const target = radixMatch[2].toLowerCase();
    const formatted =
      target === 'hex'
        ? `0x${val.toString(16).toUpperCase()}`
        : target === 'bin'
          ? `0b${val.toString(2)}`
          : target === 'oct'
            ? `0o${val.toString(8)}`
            : val.toString(10);
    return {
      expression: input,
      formatted,
      detail: `${radixMatch[1]} (${target.toUpperCase()})`,
    };
  }

  // 2. Unit conversion: e.g. "10 km to m", "512mb to gb", "100c to f"
  const unitMatch = input.match(/^(-?\d+(?:\.\d+)?)\s*([a-zA-Z]+)\s+(?:to|in|->)\s+([a-zA-Z]+)$/i);
  if (unitMatch) {
    const num = Number(unitMatch[1]);
    const from = unitMatch[2].toLowerCase();
    const to = unitMatch[3].toLowerCase();
    const converted = convertUnits(num, from, to);
    if (converted !== null) {
      return {
        expression: input,
        formatted: `${formatNumber(converted)} ${unitMatch[3]}`,
        detail: `${unitMatch[1]} ${unitMatch[2]} = ${formatNumber(converted)} ${unitMatch[3]}`,
      };
    }
  }

  // 3. Direct hex/bin/oct literal inspection (e.g. "0xff" -> 255)
  if (/^(?:0x[0-9a-f]+|0b[01]+|0o[0-7]+)$/i.test(input)) {
    const val = parseIntegerLiteral(input);
    if (val !== null) {
      return {
        expression: input,
        formatted: val.toString(10),
        detail: `DEC: ${val} | HEX: 0x${val.toString(16).toUpperCase()} | BIN: 0b${val.toString(2)}`,
      };
    }
  }

  // 4. Require at least one operator, parenthesis, or math function so plain numbers don't hijack app search
  const looksLikeExpr = /[+\-*/%^()!]|\b(?:sin|cos|tan|asin|acos|atan|sqrt|cbrt|abs|ln|log|log10|log2|exp|floor|ceil|round|pow|min|max|pi)\b/i.test(
    input,
  );
  if (!looksLikeExpr) return null;

  // Reject inputs with letters that aren't known math functions/constants/hex
  try {
    const tokens = tokenize(input);
    if (!tokens || tokens.length === 0) return null;
    const parser = new MathParser(tokens);
    const value = parser.parseExpression();
    if (!parser.isAtEnd() || !Number.isFinite(value)) return null;
    const formatted = formatNumber(value);
    return {
      expression: input,
      formatted,
      detail: `${input} = ${formatted}`,
    };
  } catch {
    return null;
  }
}

function parseIntegerLiteral(s: string): number | null {
  const lower = s.toLowerCase();
  if (lower.startsWith('0x')) return Number.parseInt(lower.slice(2), 16);
  if (lower.startsWith('0b')) return Number.parseInt(lower.slice(2), 2);
  if (lower.startsWith('0o')) return Number.parseInt(lower.slice(2), 8);
  const n = Number.parseInt(lower, 10);
  return Number.isNaN(n) ? null : n;
}

function convertUnits(value: number, from: string, to: string): number | null {
  if (from === to) return value;
  // Temperature
  if (from === 'c' && to === 'f') return (value * 9) / 5 + 32;
  if (from === 'f' && to === 'c') return ((value - 32) * 5) / 9;
  if (from === 'c' && to === 'k') return value + 273.15;
  if (from === 'k' && to === 'c') return value - 273.15;
  if (from === 'f' && to === 'k') return ((value - 32) * 5) / 9 + 273.15;
  if (from === 'k' && to === 'f') return ((value - 273.15) * 9) / 5 + 32;

  for (const table of [LENGTH_UNITS, WEIGHT_UNITS, DATA_UNITS]) {
    if (from in table && to in table) {
      return (value * table[from]) / table[to];
    }
  }
  return null;
}

export function formatNumber(n: number): string {
  if (Object.is(n, -0)) return '0';
  if (Number.isInteger(n) && Math.abs(n) < 1e15) {
    return n.toString();
  }
  const fixed = Number(n.toPrecision(12));
  return fixed.toString();
}

type Token =
  | { type: 'num'; value: number }
  | { type: 'ident'; value: string }
  | { type: 'op'; value: string }
  | { type: 'lparen' }
  | { type: 'rparen' }
  | { type: 'comma' };

function tokenize(input: string): Token[] | null {
  const tokens: Token[] = [];
  let i = 0;
  while (i < input.length) {
    const ch = input[i];
    if (/\s/.test(ch)) {
      i++;
      continue;
    }
    if (ch === '(') {
      tokens.push({ type: 'lparen' });
      i++;
      continue;
    }
    if (ch === ')') {
      tokens.push({ type: 'rparen' });
      i++;
      continue;
    }
    if (ch === ',') {
      tokens.push({ type: 'comma' });
      i++;
      continue;
    }
    if ('+-*/%^!'.includes(ch)) {
      // Support ** as ^
      if (ch === '*' && input[i + 1] === '*') {
        tokens.push({ type: 'op', value: '^' });
        i += 2;
      } else {
        tokens.push({ type: 'op', value: ch });
        i++;
      }
      continue;
    }
    // Number (hex/bin/oct or decimal)
    if (/[0-9.]/.test(ch)) {
      const rest = input.slice(i);
      const prefMatch = rest.match(/^(?:0x[0-9a-fA-F]+|0b[01]+|0o[0-7]+)/);
      if (prefMatch) {
        const val = parseIntegerLiteral(prefMatch[0]);
        if (val === null) return null;
        tokens.push({ type: 'num', value: val });
        i += prefMatch[0].length;
        continue;
      }
      const numMatch = rest.match(/^(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?/);
      if (!numMatch) return null;
      tokens.push({ type: 'num', value: Number(numMatch[0]) });
      i += numMatch[0].length;
      continue;
    }
    // Identifier
    if (/[a-zA-Z_]/.test(ch)) {
      const idMatch = input.slice(i).match(/^[a-zA-Z_][a-zA-Z0-9_]*/);
      if (!idMatch) return null;
      tokens.push({ type: 'ident', value: idMatch[0].toLowerCase() });
      i += idMatch[0].length;
      continue;
    }
    return null;
  }
  return tokens;
}

const FUNCTIONS: Record<string, (...args: number[]) => number> = {
  sin: (x) => Math.sin(x),
  cos: (x) => Math.cos(x),
  tan: (x) => Math.tan(x),
  asin: (x) => Math.asin(x),
  acos: (x) => Math.acos(x),
  atan: (x) => Math.atan(x),
  sqrt: (x) => Math.sqrt(x),
  cbrt: (x) => Math.cbrt(x),
  abs: (x) => Math.abs(x),
  ln: (x) => Math.log(x),
  log: (x) => Math.log10(x),
  log10: (x) => Math.log10(x),
  log2: (x) => Math.log2(x),
  exp: (x) => Math.exp(x),
  floor: (x) => Math.floor(x),
  ceil: (x) => Math.ceil(x),
  round: (x) => Math.round(x),
  pow: (a, b) => Math.pow(a, b),
  min: (...args) => Math.min(...args),
  max: (...args) => Math.max(...args),
};

const CONSTANTS: Record<string, number> = {
  pi: Math.PI,
  e: Math.E,
};

class MathParser {
  private pos = 0;
  constructor(private readonly tokens: Token[]) {}

  isAtEnd(): boolean {
    return this.pos >= this.tokens.length;
  }

  private peek(): Token | undefined {
    return this.tokens[this.pos];
  }

  private consume(): Token {
    return this.tokens[this.pos++];
  }

  parseExpression(): number {
    let left = this.parseTerm();
    while (true) {
      const tok = this.peek();
      if (tok?.type === 'op' && (tok.value === '+' || tok.value === '-')) {
        this.consume();
        const right = this.parseTerm();
        left = tok.value === '+' ? left + right : left - right;
      } else {
        break;
      }
    }
    return left;
  }

  private parseTerm(): number {
    let left = this.parseUnary();
    while (true) {
      const tok = this.peek();
      if (tok?.type === 'op' && (tok.value === '*' || tok.value === '/' || tok.value === '%')) {
        this.consume();
        const right = this.parseUnary();
        if (tok.value === '*') left *= right;
        else if (tok.value === '/') {
          if (right === 0) throw new Error('Division by zero');
          left /= right;
        } else {
          left %= right;
        }
      } else if (tok?.type === 'lparen' || tok?.type === 'ident') {
        // Implicit multiplication e.g. 2pi or 2(3+4)
        left *= this.parseUnary();
      } else {
        break;
      }
    }
    return left;
  }

  private parseUnary(): number {
    const tok = this.peek();
    if (tok?.type === 'op' && (tok.value === '+' || tok.value === '-')) {
      this.consume();
      const val = this.parseUnary();
      return tok.value === '-' ? -val : val;
    }
    return this.parsePower();
  }

  private parsePower(): number {
    let base = this.parsePostfix();
    const tok = this.peek();
    if (tok?.type === 'op' && tok.value === '^') {
      this.consume();
      const exp = this.parseUnary();
      base = Math.pow(base, exp);
    }
    return base;
  }

  private parsePostfix(): number {
    let val = this.parsePrimary();
    while (this.peek()?.type === 'op' && (this.peek() as { type: 'op'; value: string }).value === '!') {
      this.consume();
      if (val < 0 || !Number.isInteger(val) || val > 170) {
        throw new Error('Invalid factorial');
      }
      let f = 1;
      for (let k = 2; k <= val; k++) f *= k;
      val = f;
    }
    return val;
  }

  private parsePrimary(): number {
    const tok = this.peek();
    if (!tok) throw new Error('Unexpected end');

    if (tok.type === 'num') {
      this.consume();
      return tok.value;
    }

    if (tok.type === 'lparen') {
      this.consume();
      const val = this.parseExpression();
      if (this.peek()?.type !== 'rparen') throw new Error('Missing closing parenthesis');
      this.consume();
      return val;
    }

    if (tok.type === 'ident') {
      this.consume();
      if (this.peek()?.type === 'lparen') {
        const fn = FUNCTIONS[tok.value];
        if (!fn) throw new Error(`Unknown function: ${tok.value}`);
        this.consume(); // '('
        const args: number[] = [];
        if (this.peek()?.type !== 'rparen') {
          args.push(this.parseExpression());
          while (this.peek()?.type === 'comma') {
            this.consume();
            args.push(this.parseExpression());
          }
        }
        if (this.peek()?.type !== 'rparen') throw new Error('Missing closing parenthesis');
        this.consume();
        return fn(...args);
      }
      if (tok.value in CONSTANTS) {
        return CONSTANTS[tok.value];
      }
      throw new Error(`Unknown identifier: ${tok.value}`);
    }

    throw new Error('Unexpected token');
  }
}
