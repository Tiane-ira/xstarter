import { describe, expect, it } from 'vitest';
import { evaluateCalculator } from './evaluator';

describe('evaluateCalculator', () => {
  it('evaluates arithmetic, precedence, parentheses, power, and factorial', () => {
    expect(evaluateCalculator('2 + 3 * 4')?.formatted).toBe('14');
    expect(evaluateCalculator('(2 + 3) * 4')?.formatted).toBe('20');
    expect(evaluateCalculator('2^10')?.formatted).toBe('1024');
    expect(evaluateCalculator('5!')?.formatted).toBe('120');
  });

  it('evaluates math functions and constants', () => {
    expect(evaluateCalculator('sqrt(144)')?.formatted).toBe('12');
    expect(evaluateCalculator('round(pi * 100) / 100')?.formatted).toBe('3.14');
    expect(evaluateCalculator('max(3, 9, 5)')?.formatted).toBe('9');
  });

  it('supports radix and unit conversions', () => {
    expect(evaluateCalculator('255 to hex')?.formatted).toBe('0xFF');
    expect(evaluateCalculator('0xff to dec')?.formatted).toBe('255');
    expect(evaluateCalculator('10 km to m')?.formatted).toBe('10000 m');
    expect(evaluateCalculator('512 mb to gb')?.formatted).toBe('0.5 gb');
    expect(evaluateCalculator('100 c to f')?.formatted).toBe('212 f');
  });

  it('ignores plain words or bare decimal integers', () => {
    expect(evaluateCalculator('wechat')).toBeNull();
    expect(evaluateCalculator('12345')).toBeNull();
  });
});
