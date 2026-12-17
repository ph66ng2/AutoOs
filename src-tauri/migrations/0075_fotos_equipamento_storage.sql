-- 0075: fotos das OS no Supabase Storage (bucket privado `equipamento-imagens`).
--
-- Até aqui cada foto ia inteira para `equipamento_imagens.storage_path` como data URI
-- ("data:image/jpeg;base64,…"). A partir desta versão o app grava o arquivo no bucket e a
-- coluna guarda só o caminho estável `equipamento-imagens/<empresa>/<equipamento>/<arquivo>`.
-- Linhas antigas com data URI continuam válidas e são exibidas como antes.
--
-- Por que tíquetes: o app desktop fala com o PostgreSQL direto e os perfis do AutoOS não são
-- usuários do Supabase Auth, então RLS em `storage.objects` não enxerga perfil nem permissão.
-- Nenhuma chave do Supabase fica no computador. O app confere sessão, empresa e equipamento
-- (como já faz para as linhas da tabela), grava aqui o SHA-256 de um tíquete aleatório amarrado
-- a empresa, equipamento, operação e caminhos (5 minutos, uso único) e entrega o tíquete à Edge
-- Function `fotos-equipamento`. Só ela tem a chave de serviço; consome o tíquete pela função
-- abaixo e grava, assina URL de leitura ou apaga exatamente os caminhos permitidos.
--
-- Nada roda sozinho aqui: as fotos antigas só vão para o Storage pelo binário
-- `migrar_fotos_storage`, quando alguém mandar (ver docs/FOTOS_STORAGE.md).

CREATE SCHEMA IF NOT EXISTS autoos_privado;
REVOKE ALL ON SCHEMA autoos_privado FROM PUBLIC;

CREATE TABLE IF NOT EXISTS autoos_privado.tiquetes_fotos_storage (
    tiquete_hash TEXT PRIMARY KEY,
    empresa_id INTEGER NOT NULL REFERENCES public.empresas(id) ON DELETE CASCADE,
    equipamento_id INTEGER NOT NULL,
    operacao TEXT NOT NULL,
    caminhos TEXT[] NOT NULL,
    criado_em TIMESTAMPTZ NOT NULL DEFAULT now(),
    expira_em TIMESTAMPTZ NOT NULL,
    usado_em TIMESTAMPTZ,
    CONSTRAINT ck_tiquetes_fotos_hash CHECK (tiquete_hash ~ '^[0-9a-f]{64}$'),
    CONSTRAINT fk_tiquetes_fotos_equipamento_empresa
        FOREIGN KEY (equipamento_id, empresa_id)
        REFERENCES public.equipamentos (id, empresa_id) ON DELETE CASCADE,
    CONSTRAINT ck_tiquetes_fotos_operacao CHECK (operacao IN ('GRAVAR', 'LER', 'APAGAR')),
    CONSTRAINT ck_tiquetes_fotos_caminhos
        CHECK (cardinality(caminhos) BETWEEN 1 AND 60)
);

-- Reaplicação em bancos de teste que já tenham rodado uma versão anterior desta migration:
-- descarta apenas tíquetes órfãos antes de adicionar a FK composta.
DELETE FROM autoos_privado.tiquetes_fotos_storage t
WHERE NOT EXISTS (
    SELECT 1 FROM public.equipamentos e
    WHERE e.id = t.equipamento_id AND e.empresa_id = t.empresa_id
);
DO $$ BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'autoos_privado.tiquetes_fotos_storage'::regclass
          AND conname = 'fk_tiquetes_fotos_equipamento_empresa'
    ) THEN
        ALTER TABLE autoos_privado.tiquetes_fotos_storage
            ADD CONSTRAINT fk_tiquetes_fotos_equipamento_empresa
            FOREIGN KEY (equipamento_id, empresa_id)
            REFERENCES public.equipamentos (id, empresa_id) ON DELETE CASCADE;
    END IF;
END $$;

CREATE INDEX IF NOT EXISTS idx_tiquetes_fotos_expira
    ON autoos_privado.tiquetes_fotos_storage (expira_em);

ALTER TABLE autoos_privado.tiquetes_fotos_storage ENABLE ROW LEVEL SECURITY;
ALTER TABLE autoos_privado.tiquetes_fotos_storage FORCE ROW LEVEL SECURITY;
REVOKE ALL ON autoos_privado.tiquetes_fotos_storage FROM PUBLIC;

-- Só o papel que aplica as migrations (o mesmo do app desktop) lê e grava; as funções abaixo
-- rodam como ele (SECURITY DEFINER).
DROP POLICY IF EXISTS app_desktop_tiquetes_fotos ON autoos_privado.tiquetes_fotos_storage;
CREATE POLICY app_desktop_tiquetes_fotos ON autoos_privado.tiquetes_fotos_storage
FOR ALL TO CURRENT_USER USING (true) WITH CHECK (true);

-- Caminho de foto no bucket, sempre dentro da pasta da empresa e do equipamento.
CREATE OR REPLACE FUNCTION public.autoos_caminho_foto_valido(
    p_caminho TEXT,
    p_empresa_id INTEGER,
    p_equipamento_id INTEGER
) RETURNS BOOLEAN
LANGUAGE sql
IMMUTABLE
SET search_path = pg_catalog
AS $$
    SELECT p_caminho IS NOT NULL
       AND p_empresa_id IS NOT NULL AND p_equipamento_id IS NOT NULL
       AND p_caminho ~ ('^equipamento-imagens/' || p_empresa_id::TEXT || '/'
                        || p_equipamento_id::TEXT || '/[A-Za-z0-9_-]{1,80}\.(jpg|png)$');
$$;

-- Emitido pelo app desktop (o dono do schema). Recebe só o hash: o tíquete em si nunca é gravado.
CREATE OR REPLACE FUNCTION public.autoos_fotos_emitir_tiquete(
    p_tiquete_hash TEXT,
    p_empresa_id INTEGER,
    p_equipamento_id INTEGER,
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
    IF NOT EXISTS (
        SELECT 1 FROM public.equipamentos
        WHERE id = p_equipamento_id AND empresa_id = p_empresa_id
    ) THEN
        RAISE EXCEPTION 'FOTO_EQUIPAMENTO_INVALIDO' USING ERRCODE = 'P0001';
    END IF;
    IF p_caminhos IS NULL OR cardinality(p_caminhos) = 0 THEN
        RAISE EXCEPTION 'FOTO_CAMINHO_INVALIDO' USING ERRCODE = 'P0001';
    END IF;
    IF p_operacao = 'GRAVAR' AND cardinality(p_caminhos) <> 1 THEN
        RAISE EXCEPTION 'FOTO_CAMINHO_INVALIDO' USING ERRCODE = 'P0001';
    END IF;
    FOREACH v_caminho IN ARRAY p_caminhos LOOP
        IF NOT public.autoos_caminho_foto_valido(v_caminho, p_empresa_id, p_equipamento_id) THEN
            RAISE EXCEPTION 'FOTO_CAMINHO_INVALIDO' USING ERRCODE = 'P0001';
        END IF;
    END LOOP;

    -- Limpeza oportunista: tíquete vencido não serve para nada.
    DELETE FROM autoos_privado.tiquetes_fotos_storage
    WHERE expira_em < now() - INTERVAL '1 hour';

    INSERT INTO autoos_privado.tiquetes_fotos_storage (
        tiquete_hash, empresa_id, equipamento_id, operacao, caminhos, expira_em
    ) VALUES (
        p_tiquete_hash, p_empresa_id, p_equipamento_id, p_operacao, p_caminhos,
        now() + INTERVAL '5 minutes'
    );
END;
$$;

-- Consumido pela Edge Function (service_role). Uso único: a primeira chamada válida leva.
-- Para APAGAR, devolve só os caminhos que nenhuma foto do banco referencia mais.
CREATE OR REPLACE FUNCTION public.autoos_fotos_usar_tiquete(
    p_tiquete_hash TEXT,
    p_operacao TEXT
) RETURNS TABLE (empresa_id INTEGER, equipamento_id INTEGER, caminho TEXT)
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog
AS $$
DECLARE
    v_tiquete autoos_privado.tiquetes_fotos_storage%ROWTYPE;
BEGIN
    UPDATE autoos_privado.tiquetes_fotos_storage t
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
    SELECT v_tiquete.empresa_id, v_tiquete.equipamento_id, c.caminho
    FROM unnest(v_tiquete.caminhos) AS c(caminho)
    WHERE public.autoos_caminho_foto_valido(c.caminho, v_tiquete.empresa_id, v_tiquete.equipamento_id)
      AND (p_operacao <> 'APAGAR' OR NOT EXISTS (
          SELECT 1 FROM public.equipamento_imagens i WHERE i.storage_path = c.caminho
      ));
END;
$$;

REVOKE ALL ON FUNCTION public.autoos_fotos_emitir_tiquete(TEXT, INTEGER, INTEGER, TEXT, TEXT[]) FROM PUBLIC;
REVOKE ALL ON FUNCTION public.autoos_fotos_usar_tiquete(TEXT, TEXT) FROM PUBLIC;

DO $$
DECLARE
    papel TEXT;
BEGIN
    FOR papel IN SELECT rolname FROM pg_roles WHERE rolname IN ('anon', 'authenticated', 'service_role')
    LOOP
        EXECUTE format('REVOKE ALL ON SCHEMA autoos_privado FROM %I', papel);
        EXECUTE format('REVOKE ALL ON autoos_privado.tiquetes_fotos_storage FROM %I', papel);
        EXECUTE format('REVOKE ALL ON FUNCTION public.autoos_fotos_emitir_tiquete(TEXT, INTEGER, INTEGER, TEXT, TEXT[]) FROM %I', papel);
    END LOOP;
    FOR papel IN SELECT rolname FROM pg_roles WHERE rolname IN ('anon', 'authenticated')
    LOOP
        EXECUTE format('REVOKE ALL ON FUNCTION public.autoos_fotos_usar_tiquete(TEXT, TEXT) FROM %I', papel);
    END LOOP;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'service_role') THEN
        GRANT EXECUTE ON FUNCTION public.autoos_fotos_usar_tiquete(TEXT, TEXT) TO service_role;
    END IF;

    -- Banco local sem a extensão Storage valida tabela e funções normalmente.
    IF to_regclass('storage.buckets') IS NOT NULL THEN
        INSERT INTO storage.buckets (id, name, public, file_size_limit, allowed_mime_types)
        VALUES ('equipamento-imagens', 'equipamento-imagens', FALSE, 3145728,
                ARRAY['image/jpeg', 'image/png'])
        ON CONFLICT (id) DO UPDATE SET public = FALSE,
            file_size_limit = EXCLUDED.file_size_limit,
            allowed_mime_types = EXCLUDED.allowed_mime_types;
        -- Restritiva: anula qualquer política permissiva genérica para anon/authenticated.
        -- Só a chave de serviço (Edge Functions) passa, e ela não aplica RLS.
        DROP POLICY IF EXISTS equipamento_imagens_privadas ON storage.objects;
        CREATE POLICY equipamento_imagens_privadas ON storage.objects AS RESTRICTIVE FOR ALL
            TO anon, authenticated USING (bucket_id <> 'equipamento-imagens')
            WITH CHECK (bucket_id <> 'equipamento-imagens');
    END IF;
END;
$$;
