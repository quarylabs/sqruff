-- Databricks notebook source
%tensorboard --logdir logs

-- COMMAND ----------

%%profile

-- COMMAND ----------

%uv pip install pandas

-- COMMAND ----------

%%oprofile

-- COMMAND ----------

%skip

-- COMMAND ----------

%set_cell_max_output_size_in_mb 2

-- COMMAND ----------

SELECT 1

-- COMMAND ----------

%tensorboard --logdir logs

-- COMMAND ----------

%%profile

-- COMMAND ----------

%uv pip install pandas
