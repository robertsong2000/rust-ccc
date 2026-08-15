#ifndef _CCC_STDLIB_H
#define _CCC_STDLIB_H
void *malloc(unsigned long n);
void *calloc(unsigned long n, unsigned long sz);
void *realloc(void *p, unsigned long n);
void free(void *p);
void exit(int code);
void abort(void);
int atoi(const char *s);
long atol(const char *s);
long strtol(const char *s, char **end, int base);
unsigned long strtoul(const char *s, char **end, int base);
int rand(void);
void srand(unsigned int seed);
int abs(int x);
long labs(long x);
void qsort(void *base, unsigned long n, unsigned long sz, int (*cmp)(const void *, const void *));
void *bsearch(const void *key, const void *base, unsigned long n, unsigned long sz, int (*cmp)(const void *, const void *));
#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1
#define RAND_MAX 2147483647
#endif
