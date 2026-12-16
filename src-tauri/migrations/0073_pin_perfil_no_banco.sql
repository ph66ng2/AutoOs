-- 0073: PIN de cada perfil no banco, atrás da flag `configuracoes_sistema.pin_no_banco`
-- (desligada por padrão). Com a flag desligada nada muda: o PIN continua no keyring de cada
-- computador e esta tabela fica vazia.
--
-- Esquema do verificador (nenhum PIN em texto puro chega ao banco):
--   1. O app calcula Argon2id do PIN com o sal e os parâmetros do perfil (formato PHC, o mesmo
--      do keyring: `$argon2id$v=19$m=…,t=…,p=…$<sal>$<hash>`).
--   2. O banco guarda só o prefixo público (`argon2_parametros` = algoritmo, versão, custos e sal)
--      e um bcrypt (pgcrypto) do `<hash>` do Argon2 (`pin_hash`). O `<hash>` do Argon2 em si nunca
--      é gravado, e nem ele nem o bcrypt saem do banco por nenhuma função.
--   3. Para verificar, o app pede o prefixo, recalcula o Argon2 do PIN digitado e envia só o
--      `<hash>` (a "prova"). A função compara com o bcrypt guardado, conta a tentativa e devolve
--      CERTO/ERRADO/BLOQUEADO. O bcrypt sobre o Argon2 impede que um vazamento da tabela vire
--      senha (a prova não está guardada em lugar nenhum) e encarece a força bruta (Argon2 + bcrypt
--      por palpite). Assim os hashes Argon2 que já estão nos keyrings podem ser migrados sem o PIN
--      e verificados no servidor, com o mesmo formato dos PINs definidos já no banco.
--
-- Tentativas: 5 erros bloqueiam o perfil por 15 minutos em todos os computadores (linha travada
-- com FOR UPDATE). O sucesso zera o contador. Auditoria em `security_audit_log`, sem PIN nem hash.
--
-- A tabela fica no schema privado (fora da API do Supabase, 0066/0068), com RLS ligado e sem
-- política para nenhum papel: só o dono (o papel que aplica as migrations, o mesmo do app) passa,
-- e só pelas funções abaixo. Nada é concedido a PUBLIC/anon/authenticated/service_role.

CREATE EXTENSION IF NOT EXISTS pgcrypto;

CREATE SCHEMA IF NOT EXISTS autoos_privado;
REVOKE ALL ON SCHEMA autoos_privado FROM PUBLIC;

ALTER TABLE public.configuracoes_sistema
    ADD COLUMN IF NOT EXISTS pin_no_banco BOOLEAN NOT NULL DEFAULT false;

DO $$ BEGIN
    ALTER TABLE public.security_profiles
        ADD CONSTRAINT uq_security_profiles_id_empresa UNIQUE (id, empresa_id);
EXCEPTION WHEN duplicate_object OR duplicate_table THEN NULL;
END; $$;

CREATE TABLE IF NOT EXISTS autoos_privado.pins_perfil (
    profile_id INTEGER PRIMARY KEY,
    empresa_id INTEGER NOT NULL,
    -- Prefixo PHC público: `$argon2id$v=19$m=…,t=…,p=…$<sal>`.
    argon2_parametros TEXT NOT NULL,
    -- bcrypt (pgcrypto, `$2a$`) do `<hash>` do Argon2.
    pin_hash TEXT NOT NULL,
    algoritmo TEXT NOT NULL DEFAULT 'ARGON2ID_BCRYPT_V1',
    origem TEXT NOT NULL,
    pin_versao INTEGER NOT NULL DEFAULT 1,
    tentativas_falhas INTEGER NOT NULL DEFAULT 0,
    bloqueado_ate TIMESTAMPTZ,
    ultimo_sucesso_em TIMESTAMPTZ,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT now(),
    atualizado_em TIMESTAMPTZ NOT NULL DEFAULT now(),
    atualizado_por_profile_id INTEGER,
    CONSTRAINT fk_pins_perfil_perfil FOREIGN KEY (profile_id, empresa_id)
        REFERENCES public.security_profiles(id, empresa_id) ON DELETE CASCADE ON UPDATE CASCADE,
    CONSTRAINT fk_pins_perfil_ator FOREIGN KEY (atualizado_por_profile_id)
        REFERENCES public.security_profiles(id) ON DELETE SET NULL,
    CONSTRAINT ck_pins_perfil_origem CHECK (origem IN ('DEFINIDO', 'MIGRADO', 'RESET', 'RECUPERACAO')),
    CONSTRAINT ck_pins_perfil_algoritmo CHECK (algoritmo = 'ARGON2ID_BCRYPT_V1'),
    CONSTRAINT ck_pins_perfil_parametros
        CHECK (argon2_parametros ~ '^\$argon2id\$v=19\$m=[0-9]+,t=[0-9]+,p=[0-9]+\$[A-Za-z0-9+/]+$'),
    CONSTRAINT ck_pins_perfil_hash CHECK (pin_hash ~ '^\$2[abxy]\$[0-9]{2}\$'),
    CONSTRAINT ck_pins_perfil_versao CHECK (pin_versao >= 1),
    CONSTRAINT ck_pins_perfil_tentativas CHECK (tentativas_falhas >= 0)
);

CREATE INDEX IF NOT EXISTS idx_pins_perfil_empresa ON autoos_privado.pins_perfil (empresa_id);

ALTER TABLE autoos_privado.pins_perfil ENABLE ROW LEVEL SECURITY;
REVOKE ALL ON autoos_privado.pins_perfil FROM PUBLIC;

-- ─── Funções auxiliares (internas) ───────────────────────────────────────────

-- Igualdade em tempo constante: compara os SHA-256 das duas entradas byte a byte, sem sair cedo.
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_iguais(p_a TEXT, p_b TEXT)
RETURNS BOOLEAN
LANGUAGE plpgsql
IMMUTABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v_a BYTEA;
    v_b BYTEA;
    v_dif INTEGER := 0;
BEGIN
    IF p_a IS NULL OR p_b IS NULL THEN
        RETURN false;
    END IF;
    v_a := sha256(convert_to(p_a, 'UTF8'));
    v_b := sha256(convert_to(p_b, 'UTF8'));
    FOR i IN 0..31 LOOP
        v_dif := v_dif | (get_byte(v_a, i) # get_byte(v_b, i));
    END LOOP;
    RETURN v_dif = 0;
END;
$$;

-- Separa um PHC Argon2id em prefixo público e hash. Recusa qualquer outro formato (inclusive os
-- SHA-256 legados do keyring) e custos fora da faixa: abaixo do padrão do app (m=19456, t=2) o
-- verificador ficaria fraco; acima, um valor gravado de propósito faria os outros computadores
-- gastarem memória demais a cada desbloqueio.
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_separar_phc(
    p_phc TEXT,
    OUT parametros TEXT,
    OUT hash TEXT
)
LANGUAGE plpgsql
IMMUTABLE
SET search_path = pg_catalog
AS $$
DECLARE
    v_partes TEXT[];
BEGIN
    v_partes := regexp_match(
        coalesce(p_phc, ''),
        '^(\$argon2id\$v=19\$m=([0-9]{1,7}),t=([0-9]{1,3}),p=([0-9]{1,3})\$[A-Za-z0-9+/]{11,64})\$([A-Za-z0-9+/]{43})$'
    );
    IF v_partes IS NULL
       OR v_partes[2]::INTEGER NOT BETWEEN 19456 AND 262144
       OR v_partes[3]::INTEGER NOT BETWEEN 2 AND 10
       OR v_partes[4]::INTEGER NOT BETWEEN 1 AND 8 THEN
        RAISE EXCEPTION 'AUTOOS_PIN_HASH_INVALIDO' USING ERRCODE = '22023';
    END IF;
    parametros := v_partes[1];
    hash := v_partes[5];
END;
$$;

-- bcrypt do hash Argon2. O hash tem 43 caracteres, abaixo do limite de 72 bytes do bcrypt.
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_bcrypt(p_hash TEXT)
RETURNS TEXT
LANGUAGE sql
VOLATILE
SET search_path = pg_catalog, extensions, public
AS $$
    SELECT crypt(p_hash, gen_salt('bf', 10))
$$;

CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_auditar(
    p_evento TEXT,
    p_profile_id INTEGER,
    p_empresa_id INTEGER,
    p_detalhe TEXT,
    p_sucesso BOOLEAN
)
RETURNS VOID
LANGUAGE sql
VOLATILE
SET search_path = pg_catalog
AS $$
    INSERT INTO public.security_audit_log (event_type, profile_id, profile_name, details, success, empresa_id)
    SELECT p_evento, p_profile_id,
           (SELECT nome FROM public.security_profiles WHERE id = p_profile_id AND empresa_id = p_empresa_id),
           p_detalhe, p_sucesso, p_empresa_id
$$;

-- O perfil precisa existir, estar ativo e ser da empresa informada. A mensagem é a mesma para
-- "não existe" e "é de outra empresa".
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_exigir_perfil(p_profile_id INTEGER, p_empresa_id INTEGER)
RETURNS VOID
LANGUAGE plpgsql
STABLE
SET search_path = pg_catalog
AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM public.security_profiles
         WHERE id = p_profile_id AND empresa_id = p_empresa_id AND ativo
    ) THEN
        RAISE EXCEPTION 'AUTOOS_PIN_PERFIL_INDISPONIVEL' USING ERRCODE = 'P0002';
    END IF;
END;
$$;

-- Grava (ou troca) o verificador. Zera tentativas e bloqueio e sobe a versão.
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_gravar(
    p_profile_id INTEGER,
    p_empresa_id INTEGER,
    p_phc TEXT,
    p_origem TEXT,
    p_ator INTEGER
)
RETURNS TABLE (pin_versao INTEGER, ja_existia BOOLEAN)
LANGUAGE plpgsql
VOLATILE
SET search_path = pg_catalog
AS $$
DECLARE
    v_phc RECORD;
    v_existia BOOLEAN;
    v_versao INTEGER;
BEGIN
    SELECT * INTO v_phc FROM autoos_privado.autoos_pin_separar_phc(p_phc);
    SELECT true INTO v_existia FROM autoos_privado.pins_perfil p
     WHERE p.profile_id = p_profile_id FOR UPDATE;
    INSERT INTO autoos_privado.pins_perfil AS p
        (profile_id, empresa_id, argon2_parametros, pin_hash, origem, atualizado_por_profile_id)
    VALUES (p_profile_id, p_empresa_id, v_phc.parametros, autoos_privado.autoos_pin_bcrypt(v_phc.hash), p_origem, p_ator)
    ON CONFLICT (profile_id) DO UPDATE
        SET empresa_id = EXCLUDED.empresa_id,
            argon2_parametros = EXCLUDED.argon2_parametros,
            pin_hash = EXCLUDED.pin_hash,
            origem = EXCLUDED.origem,
            pin_versao = p.pin_versao + 1,
            tentativas_falhas = 0,
            bloqueado_ate = NULL,
            atualizado_em = now(),
            atualizado_por_profile_id = EXCLUDED.atualizado_por_profile_id
    RETURNING p.pin_versao INTO v_versao;
    pin_versao := v_versao;
    ja_existia := coalesce(v_existia, false);
    RETURN NEXT;
END;
$$;

-- ─── RPCs usadas pelo app ────────────────────────────────────────────────────

-- Estado do PIN do perfil, sem hash: se tem PIN, o prefixo público para o app calcular a prova,
-- a versão (para a verificação não usar um prefixo antigo) e o bloqueio em vigor.
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_status(p_profile_id INTEGER, p_empresa_id INTEGER)
RETURNS TABLE (
    tem_pin BOOLEAN,
    argon2_parametros TEXT,
    pin_versao INTEGER,
    tentativas_falhas INTEGER,
    bloqueado_ate TIMESTAMPTZ
)
LANGUAGE sql
STABLE
SECURITY DEFINER
SET search_path = pg_catalog
AS $$
    SELECT p.profile_id IS NOT NULL,
           p.argon2_parametros,
           p.pin_versao,
           CASE WHEN p.bloqueado_ate IS NOT NULL AND p.bloqueado_ate <= now() THEN 0 ELSE coalesce(p.tentativas_falhas, 0) END,
           CASE WHEN p.bloqueado_ate > now() THEN p.bloqueado_ate END
      FROM (SELECT 1) AS um
      LEFT JOIN autoos_privado.pins_perfil p
        ON p.profile_id = p_profile_id AND p.empresa_id = p_empresa_id
$$;

-- Perfis da empresa com PIN no banco (só IDs).
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_perfis_com_pin(p_empresa_id INTEGER)
RETURNS SETOF INTEGER
LANGUAGE sql
STABLE
SECURITY DEFINER
SET search_path = pg_catalog
AS $$
    SELECT profile_id FROM autoos_privado.pins_perfil WHERE empresa_id = p_empresa_id
$$;

-- Confere a prova. Resultados: CERTO, ERRADO, BLOQUEADO, SEM_PIN e DESATUALIZADO (o PIN mudou
-- depois que o app leu o prefixo; não conta tentativa e o app relê o status).
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_verificar(
    p_profile_id INTEGER,
    p_empresa_id INTEGER,
    p_pin_versao INTEGER,
    p_prova TEXT
)
RETURNS TABLE (resultado TEXT, bloqueado_ate TIMESTAMPTZ, tentativas_restantes INTEGER)
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, extensions, public
AS $$
DECLARE
    c_max_tentativas CONSTANT INTEGER := 5;
    c_bloqueio CONSTANT INTERVAL := interval '15 minutes';
    v_pin autoos_privado.pins_perfil%ROWTYPE;
    v_certo BOOLEAN;
    v_tentativas INTEGER;
BEGIN
    SELECT * INTO v_pin FROM autoos_privado.pins_perfil p
     WHERE p.profile_id = p_profile_id AND p.empresa_id = p_empresa_id
       FOR UPDATE;
    IF NOT FOUND THEN
        RETURN QUERY SELECT 'SEM_PIN'::TEXT, NULL::TIMESTAMPTZ, NULL::INTEGER;
        RETURN;
    END IF;

    IF v_pin.bloqueado_ate IS NOT NULL THEN
        IF v_pin.bloqueado_ate > now() THEN
            RETURN QUERY SELECT 'BLOQUEADO'::TEXT, v_pin.bloqueado_ate, 0;
            RETURN;
        END IF;
        -- O bloqueio venceu: começa uma nova série de tentativas.
        v_pin.tentativas_falhas := 0;
        v_pin.bloqueado_ate := NULL;
    END IF;

    IF p_pin_versao IS DISTINCT FROM v_pin.pin_versao THEN
        RETURN QUERY SELECT 'DESATUALIZADO'::TEXT, NULL::TIMESTAMPTZ, c_max_tentativas - v_pin.tentativas_falhas;
        RETURN;
    END IF;

    v_certo := coalesce(p_prova, '') ~ '^[A-Za-z0-9+/]{43}$'
               AND autoos_privado.autoos_pin_iguais(crypt(p_prova, v_pin.pin_hash), v_pin.pin_hash);

    IF v_certo THEN
        UPDATE autoos_privado.pins_perfil p
           SET tentativas_falhas = 0, bloqueado_ate = NULL, ultimo_sucesso_em = now()
         WHERE p.profile_id = p_profile_id;
        RETURN QUERY SELECT 'CERTO'::TEXT, NULL::TIMESTAMPTZ, c_max_tentativas;
        RETURN;
    END IF;

    v_tentativas := v_pin.tentativas_falhas + 1;
    IF v_tentativas >= c_max_tentativas THEN
        UPDATE autoos_privado.pins_perfil p
           SET tentativas_falhas = v_tentativas, bloqueado_ate = now() + c_bloqueio
         WHERE p.profile_id = p_profile_id;
        PERFORM autoos_privado.autoos_pin_auditar('PIN_DB_FALHA', p_profile_id, p_empresa_id, 'PIN inválido', false);
        PERFORM autoos_privado.autoos_pin_auditar('PIN_DB_BLOQUEADO', p_profile_id, p_empresa_id,
            format('Perfil bloqueado por %s minutos após %s tentativas inválidas', 15, c_max_tentativas), false);
        RETURN QUERY SELECT 'BLOQUEADO'::TEXT, now() + c_bloqueio, 0;
        RETURN;
    END IF;

    UPDATE autoos_privado.pins_perfil p
       SET tentativas_falhas = v_tentativas, bloqueado_ate = NULL
     WHERE p.profile_id = p_profile_id;
    PERFORM autoos_privado.autoos_pin_auditar('PIN_DB_FALHA', p_profile_id, p_empresa_id, 'PIN inválido', false);
    RETURN QUERY SELECT 'ERRADO'::TEXT, NULL::TIMESTAMPTZ, c_max_tentativas - v_tentativas;
END;
$$;

-- Define ou troca o PIN (origem DEFINIDO) ou grava o PIN da recuperação com as credenciais do
-- banco (RECUPERACAO). Quem chama já conferiu PIN atual, permissão ou credenciais. Devolve a versão.
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_definir(
    p_profile_id INTEGER,
    p_empresa_id INTEGER,
    p_phc TEXT,
    p_origem TEXT,
    p_ator INTEGER
)
RETURNS INTEGER
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog
AS $$
DECLARE
    v_gravado RECORD;
BEGIN
    IF p_origem IS NULL OR p_origem NOT IN ('DEFINIDO', 'RECUPERACAO') THEN
        RAISE EXCEPTION 'AUTOOS_PIN_ORIGEM_INVALIDA' USING ERRCODE = '22023';
    END IF;
    PERFORM autoos_privado.autoos_pin_exigir_perfil(p_profile_id, p_empresa_id);
    IF p_ator IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM public.security_profiles WHERE id = p_ator AND empresa_id = p_empresa_id
    ) THEN
        RAISE EXCEPTION 'AUTOOS_PIN_PERFIL_INDISPONIVEL' USING ERRCODE = 'P0002';
    END IF;

    SELECT * INTO v_gravado FROM autoos_privado.autoos_pin_gravar(p_profile_id, p_empresa_id, p_phc, p_origem, p_ator);
    PERFORM autoos_privado.autoos_pin_auditar(
        CASE WHEN p_origem = 'RECUPERACAO' THEN 'PIN_DB_RECUPERADO'
             WHEN v_gravado.ja_existia THEN 'PIN_DB_ALTERADO'
             ELSE 'PIN_DB_DEFINIDO' END,
        p_profile_id, p_empresa_id,
        CASE WHEN p_ator IS NULL THEN 'PIN gravado no banco'
             ELSE format('PIN gravado no banco pelo perfil %s', p_ator) END,
        true);
    RETURN v_gravado.pin_versao;
END;
$$;

-- Migração do keyring: grava o hash Argon2 local SOMENTE se o perfil ainda não tem PIN no banco
-- (o primeiro hash enviado vence). Devolve GRAVADO ou EXISTENTE. SHA-256 legado é recusado.
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_migrar_hash(
    p_profile_id INTEGER,
    p_empresa_id INTEGER,
    p_phc TEXT
)
RETURNS TEXT
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog
AS $$
DECLARE
    v_phc RECORD;
    v_inseridos INTEGER;
BEGIN
    PERFORM autoos_privado.autoos_pin_exigir_perfil(p_profile_id, p_empresa_id);
    SELECT * INTO v_phc FROM autoos_privado.autoos_pin_separar_phc(p_phc);
    INSERT INTO autoos_privado.pins_perfil (profile_id, empresa_id, argon2_parametros, pin_hash, origem)
    VALUES (p_profile_id, p_empresa_id, v_phc.parametros, autoos_privado.autoos_pin_bcrypt(v_phc.hash), 'MIGRADO')
    ON CONFLICT (profile_id) DO NOTHING;
    GET DIAGNOSTICS v_inseridos = ROW_COUNT;
    IF v_inseridos = 1 THEN
        PERFORM autoos_privado.autoos_pin_auditar('PIN_DB_MIGRADO', p_profile_id, p_empresa_id,
            'PIN deste computador migrado para o banco', true);
        RETURN 'GRAVADO';
    END IF;
    PERFORM autoos_privado.autoos_pin_auditar('PIN_DB_MIGRACAO_IGNORADA', p_profile_id, p_empresa_id,
        'O perfil já tinha PIN no banco; o PIN deste computador não foi enviado', true);
    RETURN 'EXISTENTE';
END;
$$;

-- Reset com o código de uso único (`codigos_primeiro_acesso`, 0041): consome o código e grava o
-- PIN novo na mesma transação. O app confere o código antes (hash Argon2 e contagem de palpites,
-- como hoje); aqui só se garante que ele ainda vale, é deste perfil e é usado uma única vez.
-- Devolve REDEFINIDO ou CODIGO_INVALIDO.
CREATE OR REPLACE FUNCTION autoos_privado.autoos_pin_redefinir_com_codigo(
    p_profile_id INTEGER,
    p_empresa_id INTEGER,
    p_codigo_id INTEGER,
    p_phc TEXT
)
RETURNS TEXT
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog
AS $$
DECLARE
    v_consumidos INTEGER;
BEGIN
    PERFORM autoos_privado.autoos_pin_exigir_perfil(p_profile_id, p_empresa_id);
    -- Valida o hash antes de gastar o código.
    PERFORM autoos_privado.autoos_pin_separar_phc(p_phc);
    UPDATE public.codigos_primeiro_acesso
       SET usado_em = now()
     WHERE id = p_codigo_id AND profile_id = p_profile_id
       AND usado_em IS NULL AND revogado_em IS NULL AND expira_em > now();
    GET DIAGNOSTICS v_consumidos = ROW_COUNT;
    IF v_consumidos <> 1 THEN
        PERFORM autoos_privado.autoos_pin_auditar('PIN_DB_RESET_FALHOU', p_profile_id, p_empresa_id,
            'Código de redefinição já usado, revogado, expirado ou de outro perfil', false);
        RETURN 'CODIGO_INVALIDO';
    END IF;
    PERFORM autoos_privado.autoos_pin_gravar(p_profile_id, p_empresa_id, p_phc, 'RESET', p_profile_id);
    PERFORM autoos_privado.autoos_pin_auditar('PIN_DB_RESET_CODIGO', p_profile_id, p_empresa_id,
        'PIN redefinido com código de uso único', true);
    RETURN 'REDEFINIDO';
END;
$$;

-- ─── Privilégios ─────────────────────────────────────────────────────────────

DO $$
DECLARE
    v_funcao TEXT;
    v_papel TEXT;
BEGIN
    FOREACH v_funcao IN ARRAY ARRAY[
        'autoos_privado.autoos_pin_iguais(TEXT, TEXT)',
        'autoos_privado.autoos_pin_separar_phc(TEXT)',
        'autoos_privado.autoos_pin_bcrypt(TEXT)',
        'autoos_privado.autoos_pin_auditar(TEXT, INTEGER, INTEGER, TEXT, BOOLEAN)',
        'autoos_privado.autoos_pin_exigir_perfil(INTEGER, INTEGER)',
        'autoos_privado.autoos_pin_gravar(INTEGER, INTEGER, TEXT, TEXT, INTEGER)',
        'autoos_privado.autoos_pin_status(INTEGER, INTEGER)',
        'autoos_privado.autoos_pin_perfis_com_pin(INTEGER)',
        'autoos_privado.autoos_pin_verificar(INTEGER, INTEGER, INTEGER, TEXT)',
        'autoos_privado.autoos_pin_definir(INTEGER, INTEGER, TEXT, TEXT, INTEGER)',
        'autoos_privado.autoos_pin_migrar_hash(INTEGER, INTEGER, TEXT)',
        'autoos_privado.autoos_pin_redefinir_com_codigo(INTEGER, INTEGER, INTEGER, TEXT)'
    ] LOOP
        EXECUTE format('REVOKE ALL ON FUNCTION %s FROM PUBLIC', v_funcao);
        FOR v_papel IN SELECT rolname FROM pg_roles WHERE rolname IN ('anon', 'authenticated', 'service_role') LOOP
            EXECUTE format('REVOKE ALL ON FUNCTION %s FROM %I', v_funcao, v_papel);
        END LOOP;
    END LOOP;

    -- Só o papel do app (o que aplica as migrations) chama as RPCs.
    FOREACH v_funcao IN ARRAY ARRAY[
        'autoos_privado.autoos_pin_status(INTEGER, INTEGER)',
        'autoos_privado.autoos_pin_perfis_com_pin(INTEGER)',
        'autoos_privado.autoos_pin_verificar(INTEGER, INTEGER, INTEGER, TEXT)',
        'autoos_privado.autoos_pin_definir(INTEGER, INTEGER, TEXT, TEXT, INTEGER)',
        'autoos_privado.autoos_pin_migrar_hash(INTEGER, INTEGER, TEXT)',
        'autoos_privado.autoos_pin_redefinir_com_codigo(INTEGER, INTEGER, INTEGER, TEXT)'
    ] LOOP
        EXECUTE format('GRANT EXECUTE ON FUNCTION %s TO %I', v_funcao, current_user);
    END LOOP;

    FOR v_papel IN SELECT rolname FROM pg_roles WHERE rolname IN ('anon', 'authenticated', 'service_role') LOOP
        EXECUTE format('REVOKE ALL ON SCHEMA autoos_privado FROM %I', v_papel);
        EXECUTE format('REVOKE ALL ON autoos_privado.pins_perfil FROM %I', v_papel);
    END LOOP;
END;
$$;
