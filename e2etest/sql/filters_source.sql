-- 表名筛选 E2E：源库权威状态
SET client_min_messages = WARNING;

DROP TABLE IF EXISTS public.filter_skip_dml CASCADE;
DROP TABLE IF EXISTS public.filter_skip_ddl CASCADE;
DROP TABLE IF EXISTS public.filter_schema_only CASCADE;
DROP TABLE IF EXISTS public.filter_sync CASCADE;

CREATE TABLE public.filter_sync (
    id int PRIMARY KEY,
    v text,
    flag bool DEFAULT false NOT NULL
);
INSERT INTO public.filter_sync (id, v, flag) VALUES (1, 'src', true);

CREATE TABLE public.filter_schema_only (
    id int PRIMARY KEY,
    title text NOT NULL DEFAULT ''
);
INSERT INTO public.filter_schema_only (id, title) VALUES (1, 'from-source');

CREATE TABLE public.filter_skip_ddl (
    id int PRIMARY KEY,
    v text,
    extra int
);
INSERT INTO public.filter_skip_ddl (id, v, extra) VALUES (1, 'src', 42);

CREATE TABLE public.filter_skip_dml (
    id int PRIMARY KEY,
    v text
);
CREATE INDEX idx_filter_skip_dml_v ON public.filter_skip_dml (v);
INSERT INTO public.filter_skip_dml (id, v) VALUES (1, 'source');
