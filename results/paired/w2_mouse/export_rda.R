args <- commandArgs(trailingOnly = TRUE)
e <- new.env(); nm <- load(args[1], envir = e)
for (n in nm) { x <- get(n, envir = e); cat("object", n, "class", class(x), "\n")
  if (is.data.frame(x)) { cat("dim", dim(x), "\n"); print(sapply(x, function(c) paste(class(c), collapse="/")))
    write.csv(x, file.path(args[2], paste0(n, ".csv")), row.names = FALSE, na = "NA"); print(summary(x)) } }
