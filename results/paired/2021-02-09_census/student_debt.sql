SELECT v.year, v.race, v.loan_debt, p.loan_debt_pct
FROM dataset('student_debt_val.tdy.sql') v
LEFT JOIN dataset('student_debt_pct.tdy.sql') p ON p.year = v.year AND p.race = v.race
ORDER BY v.year DESC
