-- 0076: notas fiscais anexadas pelo financeiro (PDF e/ou XML), arquivos no Supabase Storage.
--
-- O banco guarda só os dados da nota e o caminho de cada arquivo no bucket privado
-- `notas-fiscais`: nunca os bytes (nem data URI, nem base64, nem o XML em coluna).
-- Caminho: notas-fiscais/<empresa_id>/<pasta da nota>/<uuid>.<pdf|xml>, com a pasta e o
-- arquivo em UUID hexadecimal (32 caracteres) gerados pelo app.
--
-- Mesmo esquema de autorização das fotos (0075): o app desktop não tem chave do Supabase; ele
-- confere sessão, permissão e empresa, grava aqui o SHA-256 de um tíquete aleatório (5 minutos,
-- uso único, preso à empresa, à operação e aos caminhos) e entrega o tíquete à Edge Function
-- `notas-fiscais`, a única com a chave de serviço.
--
-- Não usa `public.autobo_nfes` (tabela do AutoBO, outro app): ela não tem empresa_id, guarda o
-- XML no banco e não existe nos bancos locais/CI. Ver docs/NOTAS_FISCAIS.md.
--
-- Requer PostgreSQL 15+ (`ON DELETE SET NULL (coluna)`): apagar a OS ou o cliente desvincula a
-- nota em vez de apagá-la.

-- Alvo das FKs compostas de cliente (o de equipamentos existe desde a 0029).
CREATE UNIQUE INDEX IF NOT EXISTS ux_clientes_id_empresa ON public.clientes (id, empresa_id);

-- Caminho de arquivo de nota, sempre dentro da pasta da empresa.
CREATE OR REPLACE FUNCTION public.autoos_caminho_nota_valido(
    p_caminho TEXT,
    p_empresa_id INTEGER
) RETURNS BOOLEAN
LANGUAGE sql
IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT p_caminho IS NOT NULL AND p_empresa_id IS NOT NULL
       AND p_caminho ~ ('^notas-fiscais/' || p_empresa_id::TEXT
                        || '/[0-9a-f]{32}/[0-9a-f]{32}\.(pdf|xml)$');
$$;

CREATE TABLE IF NOT EXISTS public.notas_fiscais (
    id SERIAL PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES public.empresas(id) ON DELETE CASCADE,
    -- Pasta da nota no bucket (UUID hexadecimal); os arquivos ficam embaixo dela.
    pasta TEXT NOT NULL,
    equipamento_id INTEGER,
    cliente_id INTEGER,
    tipo_documento TEXT NOT NULL DEFAULT 'OUTRO',
    numero TEXT,
    serie TEXT,
    chave_acesso TEXT,
    valor_total NUMERIC(14, 2),
    data_emissao DATE,
    emitente_nome TEXT,
    emitente_documento TEXT,
    observacao TEXT,
    criado_por_profile_id INTEGER REFERENCES public.security_profiles(id) ON DELETE SET NULL,
    criado_por_nome TEXT,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT now(),
    atualizado_em TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT uq_notas_fiscais_id_empresa UNIQUE (id, empresa_id),
    CONSTRAINT uq_notas_fiscais_pasta UNIQUE (empresa_id, pasta),
    CONSTRAINT fk_notas_fiscais_equipamento_empresa
        FOREIGN KEY (equipamento_id, empresa_id)
        REFERENCES public.equipamentos (id, empresa_id) ON DELETE SET NULL (equipamento_id),
    CONSTRAINT fk_notas_fiscais_cliente_empresa
        FOREIGN KEY (cliente_id, empresa_id)
        REFERENCES public.clientes (id, empresa_id) ON DELETE SET NULL (cliente_id),
    CONSTRAINT ck_notas_fiscais_pasta CHECK (pasta ~ '^[0-9a-f]{32}$'),
    CONSTRAINT ck_notas_fiscais_tipo CHECK (tipo_documento IN ('NFE', 'NFSE', 'OUTRO')),
    CONSTRAINT ck_notas_fiscais_numero CHECK (numero IS NULL OR char_length(numero) BETWEEN 1 AND 20),
    CONSTRAINT ck_notas_fiscais_serie CHECK (serie IS NULL OR char_length(serie) BETWEEN 1 AND 5),
    CONSTRAINT ck_notas_fiscais_chave CHECK (chave_acesso IS NULL OR chave_acesso ~ '^[0-9]{44}$'),
    CONSTRAINT ck_notas_fiscais_valor CHECK (valor_total IS NULL OR valor_total >= 0),
    CONSTRAINT ck_notas_fiscais_emitente CHECK (emitente_nome IS NULL OR char_length(emitente_nome) <= 200),
    CONSTRAINT ck_notas_fiscais_documento CHECK (
        emitente_documento IS NULL OR emitente_documento ~ '^([0-9]{11}|[0-9]{14})$'
    ),
    CONSTRAINT ck_notas_fiscais_observacao CHECK (observacao IS NULL OR char_length(observacao) <= 500)
);

-- A mesma nota (pela chave de acesso) não entra duas vezes na mesma empresa.
CREATE UNIQUE INDEX IF NOT EXISTS ux_notas_fiscais_chave
    ON public.notas_fiscais (empresa_id, chave_acesso) WHERE chave_acesso IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_notas_fiscais_empresa_data
    ON public.notas_fiscais (empresa_id, data_emissao DESC NULLS LAST, id DESC);
CREATE INDEX IF NOT EXISTS idx_notas_fiscais_equipamento
    ON public.notas_fiscais (equipamento_id) WHERE equipamento_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_notas_fiscais_cliente
    ON public.notas_fiscais (cliente_id) WHERE cliente_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS public.notas_fiscais_arquivos (
    id SERIAL PRIMARY KEY,
    empresa_id INTEGER NOT NULL,
    nota_fiscal_id INTEGER NOT NULL,
    tipo TEXT NOT NULL,
    storage_path TEXT NOT NULL,
    nome_original TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    tamanho_bytes INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT fk_notas_fiscais_arquivos_nota_empresa
        FOREIGN KEY (nota_fiscal_id, empresa_id)
        REFERENCES public.notas_fiscais (id, empresa_id) ON DELETE CASCADE,
    CONSTRAINT uq_notas_fiscais_arquivos_caminho UNIQUE (storage_path),
    -- No máximo um PDF e um XML por nota.
    CONSTRAINT uq_notas_fiscais_arquivos_tipo UNIQUE (nota_fiscal_id, tipo),
    CONSTRAINT ck_notas_fiscais_arquivos_tipo CHECK (
        (tipo = 'PDF' AND mime_type = 'application/pdf' AND storage_path LIKE '%.pdf')
        OR (tipo = 'XML' AND mime_type = 'application/xml' AND storage_path LIKE '%.xml')
    ),
    CONSTRAINT ck_notas_fiscais_arquivos_caminho
        CHECK (public.autoos_caminho_nota_valido(storage_path, empresa_id)),
    CONSTRAINT ck_notas_fiscais_arquivos_tamanho CHECK (tamanho_bytes BETWEEN 1 AND 10485760),
    CONSTRAINT ck_notas_fiscais_arquivos_sha CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    CONSTRAINT ck_notas_fiscais_arquivos_nome CHECK (char_length(btrim(nome_original)) BETWEEN 1 AND 255)
);

CREATE INDEX IF NOT EXISTS idx_notas_fiscais_arquivos_nota
    ON public.notas_fiscais_arquivos (nota_fiscal_id);

-- O app (dono das tabelas) não passa pelo RLS; sem policy, anon/authenticated não veem nada.
ALTER TABLE public.notas_fiscais ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.notas_fiscais_arquivos ENABLE ROW LEVEL SECURITY;

-- Mudança feita num computador chega aos outros (lista de notas e aba da OS). O aviso leva só ids.
DROP TRIGGER IF EXISTS trg_avisar_mudanca ON public.notas_fiscais;
CREATE TRIGGER trg_avisar_mudanca AFTER INSERT OR UPDATE OR DELETE ON public.notas_fiscais
    FOR EACH ROW EXECUTE FUNCTION public.avisar_mudanca();

-- ─── Tíquetes do Storage ────────────────────────────────────────────────────

CREATE SCHEMA IF NOT EXISTS autoos_privado;
REVOKE ALL ON SCHEMA autoos_privado FROM PUBLIC;

CREATE TABLE IF NOT EXISTS autoos_privado.tiquetes_notas_fiscais (
    tiquete_hash TEXT PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES public.empresas(id) ON DELETE CASCADE,
    operacao TEXT NOT NULL,
    caminhos TEXT[] NOT NULL,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT now(),
    expira_em TIMESTAMPTZ NOT NULL,
    usado_em TIMESTAMPTZ,
    CONSTRAINT ck_tiquetes_notas_hash CHECK (tiquete_hash ~ '^[0-9a-f]{64}$'),
    CONSTRAINT ck_tiquetes_notas_operacao CHECK (operacao IN ('GRAVAR', 'LER', 'APAGAR')),
    CONSTRAINT ck_tiquetes_notas_caminhos CHECK (cardinality(caminhos) BETWEEN 1 AND 10)
);

CREATE INDEX IF NOT EXISTS idx_tiquetes_notas_expira
    ON autoos_privado.tiquetes_notas_fiscais (expira_em);

ALTER TABLE autoos_privado.tiquetes_notas_fiscais ENABLE ROW LEVEL SECURITY;
ALTER TABLE autoos_privado.tiquetes_notas_fiscais FORCE ROW LEVEL SECURITY;
REVOKE ALL ON autoos_privado.tiquetes_notas_fiscais FROM PUBLIC;

DROP POLICY IF EXISTS app_desktop_tiquetes_notas ON autoos_privado.tiquetes_notas_fiscais;
CREATE POLICY app_desktop_tiquetes_notas ON autoos_privado.tiquetes_notas_fiscais
FOR ALL TO CURRENT_USER USING (true) WITH CHECK (true);

-- Emitido pelo app desktop (o dono do schema). Recebe só o hash: o tíquete nunca é gravado.
--   GRAVAR: um caminho novo da empresa, que nenhum arquivo do banco usa;
--   LER:    caminhos de arquivos desta empresa que existem no banco;
--   APAGAR: caminhos da empresa (a função de uso libera só os que o banco já não usa).
CREATE OR REPLACE FUNCTION public.autoos_notas_emitir_tiquete(
    p_tiquete_hash TEXT,
    p_empresa_id INTEGER,
    p_operacao TEXT,
    p_caminhos TEXT[]
) RETURNS VOID
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog
AS $$
DECLARE
    v_caminho TEXT;
BEGIN
    IF NOT EXISTS (SELECT 1 FROM public.empresas WHERE id = p_empresa_id) THEN
        RAISE EXCEPTION 'NOTA_EMPRESA_INVALIDA' USING ERRCODE = 'P0001';
    END IF;
    IF p_operacao NOT IN ('GRAVAR', 'LER', 'APAGAR')
       OR p_caminhos IS NULL OR cardinality(p_caminhos) = 0 THEN
        RAISE EXCEPTION 'NOTA_CAMINHO_INVALIDO' USING ERRCODE = 'P0001';
    END IF;
    IF p_operacao = 'GRAVAR' AND cardinality(p_caminhos) <> 1 THEN
        RAISE EXCEPTION 'NOTA_CAMINHO_INVALIDO' USING ERRCODE = 'P0001';
    END IF;
    FOREACH v_caminho IN ARRAY p_caminhos LOOP
        IF NOT public.autoos_caminho_nota_valido(v_caminho, p_empresa_id) THEN
            RAISE EXCEPTION 'NOTA_CAMINHO_INVALIDO' USING ERRCODE = 'P0001';
        END IF;
        IF p_operacao = 'GRAVAR' AND EXISTS (
            SELECT 1 FROM public.notas_fiscais_arquivos a WHERE a.storage_path = v_caminho
        ) THEN
            RAISE EXCEPTION 'NOTA_CAMINHO_INVALIDO' USING ERRCODE = 'P0001';
        END IF;
        IF p_operacao = 'LER' AND NOT EXISTS (
            SELECT 1 FROM public.notas_fiscais_arquivos a
            WHERE a.storage_path = v_caminho AND a.empresa_id = p_empresa_id
        ) THEN
            RAISE EXCEPTION 'NOTA_CAMINHO_INVALIDO' USING ERRCODE = 'P0001';
        END IF;
    END LOOP;

    DELETE FROM autoos_privado.tiquetes_notas_fiscais
    WHERE expira_em < now() - INTERVAL '1 hour';

    INSERT INTO autoos_privado.tiquetes_notas_fiscais (
        tiquete_hash, empresa_id, operacao, caminhos, expira_em
    ) VALUES (
        p_tiquete_hash, p_empresa_id, p_operacao, p_caminhos, now() + INTERVAL '5 minutes'
    );
END;
$$;

-- Consumido pela Edge Function (service_role). Uso único: a primeira chamada válida leva.
CREATE OR REPLACE FUNCTION public.autoos_notas_usar_tiquete(
    p_tiquete_hash TEXT,
    p_operacao TEXT
) RETURNS TABLE (empresa_id INTEGER, caminho TEXT)
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog
AS $$
DECLARE
    v_tiquete autoos_privado.tiquetes_notas_fiscais%ROWTYPE;
BEGIN
    UPDATE autoos_privado.tiquetes_notas_fiscais t
    SET usado_em = now()
    WHERE t.tiquete_hash = p_tiquete_hash
      AND t.operacao = p_operacao
      AND t.usado_em IS NULL
      AND t.expira_em > now()
    RETURNING t.* INTO v_tiquete;

    IF NOT FOUND THEN
        RETURN;
    END IF;

    RETURN QUERY
    SELECT v_tiquete.empresa_id, c.caminho
    FROM unnest(v_tiquete.caminhos) AS c(caminho)
    WHERE public.autoos_caminho_nota_valido(c.caminho, v_tiquete.empresa_id)
      AND CASE p_operacao
            WHEN 'LER' THEN EXISTS (
                SELECT 1 FROM public.notas_fiscais_arquivos a
                WHERE a.storage_path = c.caminho AND a.empresa_id = v_tiquete.empresa_id)
            ELSE NOT EXISTS (
                SELECT 1 FROM public.notas_fiscais_arquivos a WHERE a.storage_path = c.caminho)
          END;
END;
$$;

REVOKE ALL ON FUNCTION public.autoos_notas_emitir_tiquete(TEXT, INTEGER, TEXT, TEXT[]) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.autoos_notas_usar_tiquete(TEXT, TEXT) FROM PUBLIC;

DO $$
DECLARE
    papel TEXT;
BEGIN
    FOR papel IN SELECT rolname FROM pg_roles WHERE rolname IN ('anon', 'authenticated', 'service_role')
    LOOP
        EXECUTE format('REVOKE ALL ON SCHEMA autoos_privado FROM %I', papel);
        EXECUTE format('REVOKE ALL ON autoos_privado.tiquetes_notas_fiscais FROM %I', papel);
        EXECUTE format('REVOKE ALL ON FUNCTION public.autoos_notas_emitir_tiquete(TEXT, INTEGER, TEXT, TEXT[]) FROM %I', papel);
    END LOOP;
    FOR papel IN SELECT rolname FROM pg_roles WHERE rolname IN ('anon', 'authenticated')
    LOOP
        EXECUTE format('REVOKE ALL ON public.notas_fiscais FROM %I', papel);
        EXECUTE format('REVOKE ALL ON public.notas_fiscais_arquivos FROM %I', papel);
        EXECUTE format('REVOKE ALL ON FUNCTION public.autoos_notas_usar_tiquete(TEXT, TEXT) FROM %I', papel);
    END LOOP;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role') THEN
        GRANT EXECUTE ON FUNCTION public.autoos_notas_usar_tiquete(TEXT, TEXT) TO service_role;
    END IF;

    -- Banco local sem a extensão Storage valida tabelas e funções normalmente.
    IF to_regclass('storage.buckets') IS NOT NULL THEN
        INSERT INTO storage.buckets (id, name, public, file_size_limit, allowed_mime_types)
        VALUES ('notas-fiscais', 'notas-fiscais', FALSE, 10485760,
                ARRAY['application/pdf', 'application/xml', 'text/xml'])
        ON CONFLICT (id) DO UPDATE SET public = FALSE,
            file_size_limit = EXCLUDED.file_size_limit,
            allowed_mime_types = EXCLUDED.allowed_mime_types;
        -- Restritiva: anula qualquer política permissiva genérica para anon/authenticated.
        -- Só a chave de serviço (Edge Function) passa, e ela não aplica RLS.
        DROP POLICY IF EXISTS notas_fiscais_privadas ON storage.objects;
        CREATE POLICY notas_fiscais_privadas ON storage.objects AS RESTRICTIVE FOR ALL
            TO anon, authenticated USING (bucket_id <> 'notas-fiscais')
            WITH CHECK (bucket_id <> 'notas-fiscais');
    END IF;
END;
$$;
