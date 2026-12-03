-- Apenas PostgreSQL local de testes (ex.: qa_fixo). Tabelas temporárias ocultam as
-- persistentes e tudo termina em ROLLBACK: nenhuma linha real é alterada.
--   psql "$AUTOOS_FINANCAS_TEST_DATABASE_URL" -f scripts/tests/backfill-empresa-perfis-legados.sql
\set ON_ERROR_STOP on
BEGIN;
CREATE TEMP TABLE empresas (id INTEGER PRIMARY KEY, status TEXT NOT NULL);
CREATE TEMP TABLE security_profiles (
    id INTEGER PRIMARY KEY,
    nome TEXT NOT NULL,
    empresa_id INTEGER,
    atualizado_em TIMESTAMP NOT NULL DEFAULT '2026-01-01'
);

CREATE OR REPLACE FUNCTION pg_temp.afirma(ok BOOLEAN, msg TEXT) RETURNS VOID LANGUAGE plpgsql AS
$$ BEGIN IF NOT ok THEN RAISE EXCEPTION 'FALHA: %', msg; END IF; END $$;

-- (b) zero empresas ativas (pendente/suspensa não contam): nada muda.
INSERT INTO empresas VALUES (1, 'pendente'), (2, 'suspenso');
INSERT INTO security_profiles (id, nome, empresa_id) VALUES (1, 'Admin legado', NULL), (2, 'Já vinculado', 2);
CREATE TEMP TABLE antes AS SELECT * FROM security_profiles;
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirma(NOT EXISTS (SELECT * FROM security_profiles EXCEPT SELECT * FROM antes)
    AND NOT EXISTS (SELECT * FROM antes EXCEPT SELECT * FROM security_profiles), '(b) 0 ativas deve manter tudo');

-- (c) duas empresas ativas: nada muda (também com status em caixa diferente).
UPDATE empresas SET status = 'ativo' WHERE id = 2;
INSERT INTO empresas VALUES (3, 'ATIVO');
DELETE FROM antes; INSERT INTO antes SELECT * FROM security_profiles;
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirma(NOT EXISTS (SELECT * FROM security_profiles EXCEPT SELECT * FROM antes)
    AND NOT EXISTS (SELECT * FROM antes EXCEPT SELECT * FROM security_profiles), '(c) 2+ ativas deve manter tudo');

-- (a) exatamente uma ativa (a 1 é pendente, a 3 passa a suspensa): vincula só os NULL.
UPDATE empresas SET status = 'suspenso' WHERE id = 3;
INSERT INTO security_profiles (id, nome, empresa_id) VALUES (3, 'Outro legado', NULL);
INSERT INTO security_profiles (id, nome, empresa_id) VALUES (4, 'De empresa pendente', 1);
DELETE FROM antes; INSERT INTO antes SELECT * FROM security_profiles;
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirma((SELECT COUNT(*) FROM security_profiles WHERE id IN (1, 3) AND empresa_id = 2) = 2,
    '(a) perfis NULL devem ir para a única empresa ativa');
SELECT pg_temp.afirma((SELECT COUNT(*) FROM security_profiles WHERE id IN (1, 3) AND atualizado_em > '2026-01-01') = 2,
    '(a) atualizado_em deve avançar nos perfis vinculados');
SELECT pg_temp.afirma(NOT EXISTS (
    SELECT 1 FROM security_profiles p JOIN antes a USING (id) WHERE a.empresa_id IS NOT NULL
      AND (p.empresa_id IS DISTINCT FROM a.empresa_id OR p.atualizado_em <> a.atualizado_em OR p.nome <> a.nome)),
    '(a) perfis que já tinham empresa não podem mudar');
SELECT pg_temp.afirma(NOT EXISTS (SELECT 1 FROM security_profiles WHERE empresa_id IS NULL), '(a) não deve restar perfil NULL');

-- (d) idempotente: segunda execução não altera nada.
CREATE TEMP TABLE primeira AS SELECT * FROM security_profiles;
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirma(NOT EXISTS (SELECT * FROM security_profiles EXCEPT SELECT * FROM primeira)
    AND NOT EXISTS (SELECT * FROM primeira EXCEPT SELECT * FROM security_profiles), '(d) segunda execução não pode alterar');
SELECT 'BACKFILL_0067_SQL_OK' AS resultado;
ROLLBACK;
