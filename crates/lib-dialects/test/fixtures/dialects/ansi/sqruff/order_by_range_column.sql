select a from t order by range;

select sum(a) over (order by a rows between 1 preceding and current row) from t;
