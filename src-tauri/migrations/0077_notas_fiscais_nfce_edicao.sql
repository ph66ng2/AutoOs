-- 0077: notas fiscais, segunda parte (ver docs/NOTAS_FISCAIS.md).
--
-- 1. Tipo NFC-e (modelo 65). Até aqui o XML de NFC-e entrava como NF-e; agora o tipo fica
--    guardado e aparece na lista. Nenhuma linha existente muda: as notas já gravadas como `NFE`
--    continuam `NFE` (o modelo não foi guardado na 0076; quem quiser corrige pela edição).
-- 2. `campos_do_xml`: quais campos da nota vieram do XML atual. Ao trocar ou acrescentar o XML,
--    só esses (e os vazios) recebem o valor do XML novo; o que foi digitado ou editado à mão
--    fica. Editar um campo na tela tira o campo da lista. O tipo não entra: ele sempre segue o
--    XML reconhecido.
--
-- Os arquivos continuam só no Storage: esta migration não guarda bytes.

ALTER TABLE public.notas_fiscais DROP CONSTRAINT IF EXISTS ck_notas_fiscais_tipo;
ALTER TABLE public.notas_fiscais ADD CONSTRAINT ck_notas_fiscais_tipo
    CHECK (tipo_documento IN ('NFE', 'NFCE', 'NFSE', 'OUTRO'));

ALTER TABLE public.notas_fiscais
    ADD COLUMN IF NOT EXISTS campos_do_xml TEXT[] NOT NULL DEFAULT '{}';

ALTER TABLE public.notas_fiscais DROP CONSTRAINT IF EXISTS ck_notas_fiscais_campos_do_xml;
ALTER TABLE public.notas_fiscais ADD CONSTRAINT ck_notas_fiscais_campos_do_xml CHECK (
    campos_do_xml <@ ARRAY[
        'numero', 'serie', 'chave_acesso', 'valor_total', 'data_emissao', 'emitente_nome',
        'emitente_documento'
    ]::TEXT[]
);
