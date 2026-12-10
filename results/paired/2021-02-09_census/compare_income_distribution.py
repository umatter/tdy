import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # run with python3 -P: the script folder is added by hand
import cmp_lib
cmp_lib.run(sys.argv[1], sys.argv[2], ['year', 'race', 'income_bracket'],
            ['number', 'income_median', 'income_med_moe', 'income_mean', 'income_mean_moe', 'income_distribution'])
