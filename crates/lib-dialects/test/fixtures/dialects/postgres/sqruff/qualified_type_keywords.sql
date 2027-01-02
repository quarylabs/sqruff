CREATE TYPE public."between" AS ENUM ('v');

CREATE TYPE public.between AS ENUM ('v');

CREATE TABLE t (a public.between);

CREATE TABLE t (a public.between[] NOT NULL, b public.values(3), c public."between");

SELECT a::public.between, CAST(a AS public.setof), 1::pg_catalog.int4 FROM t;
