-- 源库权威状态：覆盖列变更、CHECK、索引、外键、触发器、serial、无主键 multiset、仅源存在的表
SET client_min_messages = WARNING;

CREATE SCHEMA IF NOT EXISTS app;

CREATE TABLE public.parents (
    id int PRIMARY KEY,
    name text NOT NULL,
    email text DEFAULT ''::text NOT NULL
);
INSERT INTO public.parents (id, name, email) VALUES
    (1, 'Alice', 'a@example.com'),
    (2, 'Bob', ''),
    (3, 'Carol', 'c@example.com');

CREATE TABLE public.children (
    id int PRIMARY KEY,
    parent_id int NOT NULL REFERENCES public.parents (id),
    note text,
    CONSTRAINT children_note_chk CHECK (char_length(note) <= 100)
);
INSERT INTO public.children (id, parent_id, note) VALUES
    (1, 1, 'note1'),
    (2, 2, 'note2');

CREATE TABLE public.idx_demo (
    id int PRIMARY KEY,
    tag text
);
CREATE INDEX idx_idx_demo_tag ON public.idx_demo (tag);
INSERT INTO public.idx_demo (id, tag) VALUES (1, 'a'), (2, 'b'), (3, 'c');

CREATE TABLE public.no_pk (
    a int,
    b text
);
INSERT INTO public.no_pk (a, b) VALUES (1, 'r1'), (1, 'r1'), (2, 'r2');

CREATE OR REPLACE FUNCTION public.trg_touch () RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    NEW.updated_at := now();
    RETURN NEW;
END;
$$;

CREATE TABLE public.trg_demo (
    id int PRIMARY KEY,
    updated_at timestamptz DEFAULT now()
);
CREATE TRIGGER trg_demo_touch
    BEFORE UPDATE ON public.trg_demo
    FOR EACH ROW
    EXECUTE PROCEDURE public.trg_touch ();

INSERT INTO public.trg_demo (id, updated_at) VALUES (1, now());

CREATE TABLE public.serial_t (
    id serial PRIMARY KEY,
    v text
);
INSERT INTO public.serial_t (id, v) VALUES (1, 'x'), (2, 'y');

-- 仅源存在的表（对齐目标时应被 DROP；用于验证 DROP 与幂等）
CREATE TABLE app.only_source (
    id int PRIMARY KEY,
    msg text
);
INSERT INTO app.only_source (id, msg) VALUES (1, 'from-source'), (2, 'row2');
