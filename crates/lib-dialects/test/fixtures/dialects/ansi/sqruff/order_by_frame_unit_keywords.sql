-- range is unreserved in sqruff's ANSI grammar, so keep one bare case for the original failure.
SELECT a FROM t ORDER BY range;

SELECT a FROM t ORDER BY "groups";

SELECT a FROM t ORDER BY a, "range" DESC;

SELECT a FROM t ORDER BY "groups" + 1;

SELECT a, sum(a) OVER (ORDER BY "range" ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) FROM t;

SELECT sum(a) OVER (ORDER BY a ROWS UNBOUNDED PRECEDING) FROM t;

SELECT sum(a) OVER (ORDER BY a RANGE 1 PRECEDING) FROM t;
