import os, subprocess, sys
HERE = os.path.dirname(os.path.abspath(__file__))
PUBLISHED = "/home/umatter/tools/tdy/corpus/04_pipeline_wrangling/dand_data_wrangling/source/2) Rotten Tomatoes Movie Score/final_dataframe.csv"
sys.exit(subprocess.call([sys.executable, "-P", os.path.join(HERE, "compare_common.py"), PUBLISHED, os.path.join(HERE, "final_dataframe.out.csv")] + ["--drop", "url"]))
