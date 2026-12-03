/**
 * ╔══════════════════════════════════════════════════════════════╗
 * ║  utils.test.ts — Testes da lib utils                          ║
 * ╠══════════════════════════════════════════════════════════════╣
 * ║  Testes para funções utilitárias do projeto                   ║
 * ╚══════════════════════════════════════════════════════════════╝
 */
import { describe, it, expect } from 'vitest';
import { readFileSync } from 'node:fs';
import { cn, TOKENS_DE_ESPACO, formatCurrency, formatCurrencyOrMissing, formatDate, parseDecimalBr } from '@/lib/utils';

describe('cn (classnames utility)', () => {
  it('deve combinar classes simples', () => {
    expect(cn('foo', 'bar')).toBe('foo bar');
  });

  it('deve filtrar valores falsy', () => {
    expect(cn('foo', false && 'bar', 'baz')).toBe('foo baz');
  });

  it('deve mesclar classes Tailwind corretamente', () => {
    expect(cn('p-4', 'p-2')).toBe('p-2');
  });
});

describe('cn com os tokens da régua de espaço', () => {
  it('o ajuste da tela vence o token do componente-base', () => {
    expect(cn('p-borda', 'p-0')).toBe('p-0');
    expect(cn('gap-grupo', 'gap-0')).toBe('gap-0');
    expect(cn('space-y-junto', 'space-y-0')).toBe('space-y-0');
    expect(cn('p-borda', 'p-5')).toBe('p-5');
    expect(cn('p-6', 'p-borda')).toBe('p-borda');
    expect(cn('space-y-6', 'space-y-secao')).toBe('space-y-secao');
    expect(cn('p-borda pt-0', 'p-0')).toBe('p-0');
    expect(cn('flex flex-col space-y-junto p-borda', 'space-y-0 pb-2')).toBe('flex flex-col p-borda space-y-0 pb-2');
  });

  it('eixo parcial convive com o padding total, como no twMerge', () => {
    expect(cn('p-borda', 'px-2')).toBe('p-borda px-2');
    expect(cn('px-2', 'p-borda')).toBe('p-borda');
  });

  it('negativos entram no mesmo grupo', () => {
    expect(cn('-mx-borda', 'mx-0')).toBe('mx-0');
    expect(cn('-mx-6', '-mx-borda')).toBe('-mx-borda');
    expect(cn('-mt-borda', 'mt-2')).toBe('mt-2');
  });

  it('não mistura com outros grupos (cor, tamanho de texto)', () => {
    expect(cn('p-borda', 'text-red-500')).toBe('p-borda text-red-500');
    expect(cn('p-borda', 'text-sm')).toBe('p-borda text-sm');
    expect(cn('gap-grupo', 'bg-muted')).toBe('gap-grupo bg-muted');
    expect(cn('text-primary', 'text-sm', 'p-borda')).toBe('text-primary text-sm p-borda');
  });

  it('a lista de tokens acompanha o tailwind.config.js', () => {
    const config = readFileSync('tailwind.config.js', 'utf8');
    const bloco = config.match(/spacing:\s*\{([^}]*)\}/)?.[1] ?? '';
    const chaves = [...bloco.matchAll(/^\s*([a-z]+):/gm)].map((m) => m[1]);
    expect(chaves).toEqual([...TOKENS_DE_ESPACO]);
  });
});

describe('formatCurrency', () => {
  it('deve formatar valor como BRL', () => {
    const result = formatCurrency(1234.56);
    expect(result).toContain('1.234,56');
    expect(result).toContain('R$');
  });

  it('formata 1234.50 como a lista de serviços (R$ 1.234,50)', () => {
    expect(formatCurrency(1234.5)).toMatch(/R\$\s*1\.234,50/);
  });

  it('deve formatar zero', () => {
    const result = formatCurrency(0);
    expect(result).toContain('0,00');
  });

  it('deve formatar valores negativos', () => {
    const result = formatCurrency(-50);
    expect(result).toContain('50,00');
    expect(result).toContain('-');
  });

  it('mostra sem preço quando o valor é zero ou ausente', () => {
    expect(formatCurrencyOrMissing(0)).toBe('sem preço');
    expect(formatCurrencyOrMissing(null)).toBe('sem preço');
    expect(formatCurrencyOrMissing(15)).toContain('15,00');
  });
});

describe('parseDecimalBr', () => {
  it('aceita vírgula decimal pt-BR', () => {
    expect(parseDecimalBr('1234,50')).toBe(1234.5);
    expect(parseDecimalBr('1.234,50')).toBe(1234.5);
  });

  it('trata ponto com três dígitos como milhar pt-BR', () => {
    expect(parseDecimalBr('1.234')).toBe(1234);
  });

  it('aceita ponto decimal com até dois dígitos', () => {
    expect(parseDecimalBr('1234.50')).toBe(1234.5);
    expect(parseDecimalBr('1.5')).toBe(1.5);
  });

  it('aceita prefixo R$ e espaço não separável', () => {
    expect(parseDecimalBr('R$ 1.234,50')).toBe(1234.5);
    expect(parseDecimalBr(`R$\u00a01.234,50`)).toBe(1234.5);
    expect(parseDecimalBr('abc')).toBeNaN();
  });
});

describe('formatDate', () => {
  it('deve formatar data ISO para formato brasileiro', () => {
    const result = formatDate('2024-01-15');
    expect(result).toBe('15/01/2024');
  });

  it('deve retornar vazio para data inválida', () => {
    const result = formatDate('');
    expect(result).toBe('');
  });

  it('deve lidar com data com hora', () => {
    const result = formatDate('2024-12-25T10:30:00');
    expect(result).toBe('25/12/2024');
  });
});
