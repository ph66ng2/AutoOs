-- Executar apenas em PostgreSQL local de testes já migrado (ex.: qa_fixo). Não aplica migrations:
-- roda o SQL da 0067 dentro de uma transação que termina em ROLLBACK, então nada permanece.
--   psql "$AUTOOS_FINANCAS_TEST_DATABASE_URL" -v ON_ERROR_STOP=1 -f scripts/tests/backfill-empresa-perfis-legados.sql
\set ON_ERROR_STOP on
BEGIN;

INSERT INTO empresas (nome, email, status) VALUES
    ('Teste 0067 A', 'teste-0067-a@example.invalid', 'ativo'),
    ('Teste 0067 B', 'teste-0067-b@example.invalid', 'ativo');
CREATE TEMP TABLE t0067 AS
    SELECT (SELECT id FROM empresas WHERE email = 'teste-0067-a@example.invalid') AS a,
           (SELECT id FROM empresas WHERE email = 'teste-0067-b@example.invalid') AS b;
INSERT INTO security_profiles (nome, role, permissions, ativo, empresa_id) VALUES
    ('teste-0067-legado-admin', 'ADMIN', '[]', TRUE, NULL),
    ('teste-0067-legado-inativo', 'CUSTOM', '[]', FALSE, NULL),
    ('teste-0067-da-empresa-b', 'CUSTOM', '[]', TRUE, (SELECT b FROM t0067));

-- Só A e B contam como ativas: as demais empresas do banco de teste ficam suspensas até o ROLLBACK.
CREATE FUNCTION pg_temp.so_ativas(ids INTEGER[]) RETURNS VOID LANGUAGE sql AS $f$
    UPDATE empresas SET status = CASE WHEN id = ANY (ids) THEN 'ativo' ELSE 'suspenso' END;
$f$;
CREATE FUNCTION pg_temp.afirmar(ok BOOLEAN, msg TEXT) RETURNS VOID LANGUAGE plpgsql AS $f$
BEGIN IF NOT ok THEN RAISE EXCEPTION 'FALHOU: %', msg; END IF; END $f$;
CREATE FUNCTION pg_temp.nulos() RETURNS INTEGER LANGUAGE sql AS
    $f$ SELECT COUNT(*)::INTEGER FROM security_profiles WHERE nome LIKE 'teste-0067-%' AND empresa_id IS NULL $f$;

-- (b) nenhuma empresa ativa: nada muda
SELECT pg_temp.so_ativas(ARRAY[]::INTEGER[]);
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirmar(pg_temp.nulos() = 2, '0 ativas deve manter os 2 perfis sem empresa');

-- (c) duas empresas ativas: nada muda
SELECT pg_temp.so_ativas(ARRAY[(SELECT a FROM t0067), (SELECT b FROM t0067)]);
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirmar(pg_temp.nulos() = 2, '2 ativas deve manter os 2 perfis sem empresa');

-- (a) exatamente uma ativa: legados vinculados, perfil da empresa B intacto
SELECT pg_temp.so_ativas(ARRAY[(SELECT a FROM t0067)]);
CREATE TEMP TABLE antes AS SELECT id, atualizado_em FROM security_profiles WHERE nome = 'teste-0067-da-empresa-b';
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirmar(pg_temp.nulos() = 0, 'perfis legados deveriam ter sido vinculados');
SELECT pg_temp.afirmar(
    (SELECT COUNT(*) FROM security_profiles
      WHERE nome IN ('teste-0067-legado-admin', 'teste-0067-legado-inativo')
        AND empresa_id = (SELECT a FROM t0067)) = 2,
    'legados devem apontar para a única empresa ativa');
SELECT pg_temp.afirmar(
    (SELECT empresa_id FROM security_profiles WHERE nome = 'teste-0067-da-empresa-b') = (SELECT b FROM t0067)
    AND (SELECT atualizado_em FROM security_profiles WHERE nome = 'teste-0067-da-empresa-b') IS NOT DISTINCT FROM (SELECT atualizado_em FROM antes),
    'perfil que já tinha empresa não pode ser tocado');
SELECT pg_temp.afirmar(
    (SELECT COUNT(*) FROM security_profiles WHERE empresa_id IS NULL) = 0,
    'nenhum perfil sem empresa deve restar no banco de teste');

-- (d) idempotência: segunda execução não altera nada
CREATE TEMP TABLE depois_1 AS SELECT id, empresa_id, atualizado_em FROM security_profiles;
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirmar(
    NOT EXISTS (
        (SELECT * FROM depois_1 EXCEPT SELECT id, empresa_id, atualizado_em FROM security_profiles)
        UNION ALL
        (SELECT id, empresa_id, atualizado_em FROM security_profiles EXCEPT SELECT * FROM depois_1)),
    'segunda execução deve ser neutra');

-- empresa suspensa/pendente nunca é "a ativa"
SELECT pg_temp.so_ativas(ARRAY[]::INTEGER[]);
UPDATE empresas SET status = 'pendente' WHERE id = (SELECT a FROM t0067);
UPDATE security_profiles SET empresa_id = NULL WHERE nome = 'teste-0067-legado-admin';
\ir ../../src-tauri/migrations/0067_backfill_empresa_perfis_legados.sql
SELECT pg_temp.afirmar(pg_temp.nulos() = 1, 'empresa pendente não pode receber perfis');

ROLLBACK;
\echo BACKFILL_0067_TESTS_OK
