-- A lista fica fora do schema exposto pela API, inclusive após pg_restore --no-privileges.
-- A concessão referencia o perfil pela chave composta (id, empresa_id): a empresa da
-- concessão nunca diverge da empresa do perfil, e mudar a empresa de um perfil
-- concedido é recusado (ON UPDATE NO ACTION), nunca seguido em silêncio.
CREATE SCHEMA IF NOT EXISTS autoos_privado;
REVOKE ALL ON SCHEMA autoos_privado FROM PUBLIC;

-- Chave exigida pela FK composta; idêntica à da migração 0052 (inofensiva se já existir).
DO $$
BEGIN
    ALTER TABLE public.security_profiles
        ADD CONSTRAINT uq_security_profiles_id_empresa UNIQUE (id, empresa_id);
EXCEPTION WHEN duplicate_object OR duplicate_table THEN NULL;
END;
$$;

CREATE TABLE IF NOT EXISTS autoos_privado.administradores_plataforma (
    profile_id integer PRIMARY KEY,
    empresa_id integer NOT NULL REFERENCES public.empresas(id),
    concedido_em timestamptz NOT NULL DEFAULT now(),
    concedido_por text NOT NULL DEFAULT current_user,
    CONSTRAINT fk_administradores_plataforma_perfil_empresa
        FOREIGN KEY (profile_id, empresa_id)
        REFERENCES public.security_profiles(id, empresa_id)
        ON DELETE CASCADE ON UPDATE NO ACTION
);

ALTER TABLE autoos_privado.administradores_plataforma ENABLE ROW LEVEL SECURITY;
ALTER TABLE autoos_privado.administradores_plataforma FORCE ROW LEVEL SECURITY;
REVOKE ALL ON autoos_privado.administradores_plataforma FROM PUBLIC;

-- O dono da migração também pode executar o gatilho em PostgreSQL local
-- quando não tem BYPASSRLS. Somente um papel privilegiado pode conceder acesso.
DROP POLICY IF EXISTS leitura_gatilho_plataforma ON autoos_privado.administradores_plataforma;
CREATE POLICY leitura_gatilho_plataforma ON autoos_privado.administradores_plataforma
FOR SELECT TO CURRENT_USER USING (true);

DO $$
DECLARE
    papel text;
BEGIN
    FOR papel IN SELECT rolname FROM pg_roles WHERE rolname IN ('anon', 'authenticated', 'service_role')
    LOOP
        EXECUTE format('REVOKE ALL ON SCHEMA autoos_privado FROM %I', papel);
        EXECUTE format('REVOKE ALL ON autoos_privado.administradores_plataforma FROM %I', papel);
    END LOOP;
END;
$$;

CREATE OR REPLACE FUNCTION autoos_privado.validar_concessao_administrador_plataforma()
RETURNS trigger
LANGUAGE plpgsql
SET search_path = pg_catalog
SET row_security = off
AS $$
BEGIN
    PERFORM 1 FROM public.security_profiles
    WHERE id = NEW.profile_id AND empresa_id = NEW.empresa_id
      AND role = 'ADMIN' AND ativo AND pin_required
    FOR UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'A concessão exige um perfil Administrador ativo da mesma empresa com PIN obrigatório.';
    END IF;

    UPDATE public.codigos_primeiro_acesso SET revogado_em = now()
    WHERE profile_id = NEW.profile_id AND usado_em IS NULL AND revogado_em IS NULL;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS validar_concessao_administrador_plataforma ON autoos_privado.administradores_plataforma;
CREATE TRIGGER validar_concessao_administrador_plataforma
BEFORE INSERT OR UPDATE ON autoos_privado.administradores_plataforma
FOR EACH ROW EXECUTE FUNCTION autoos_privado.validar_concessao_administrador_plataforma();

CREATE OR REPLACE FUNCTION autoos_privado.proteger_acesso_administrador_plataforma()
RETURNS trigger
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = pg_catalog
SET row_security = on
AS $$
BEGIN
    -- A emissão de códigos e a concessão usam o mesmo bloqueio por perfil.
    PERFORM 1 FROM public.security_profiles WHERE id = NEW.profile_id FOR UPDATE;
    IF EXISTS (
        SELECT 1 FROM autoos_privado.administradores_plataforma WHERE profile_id = NEW.profile_id
    ) THEN
        RAISE EXCEPTION 'O perfil de administrador da plataforma não admite código de primeiro acesso.';
    END IF;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS proteger_acesso_administrador_plataforma ON public.codigos_primeiro_acesso;
CREATE TRIGGER proteger_acesso_administrador_plataforma
BEFORE INSERT OR UPDATE OF profile_id ON public.codigos_primeiro_acesso
FOR EACH ROW EXECUTE FUNCTION autoos_privado.proteger_acesso_administrador_plataforma();

REVOKE EXECUTE ON FUNCTION autoos_privado.validar_concessao_administrador_plataforma() FROM PUBLIC;
REVOKE EXECUTE ON FUNCTION autoos_privado.proteger_acesso_administrador_plataforma() FROM PUBLIC;
