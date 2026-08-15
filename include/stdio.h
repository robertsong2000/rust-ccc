/* Minimal bundled headers: declare libc functions only (no glibc internals). */
#ifndef _CCC_STDIO_H
#define _CCC_STDIO_H
typedef struct _IO_FILE FILE;
extern FILE *stdout;
extern FILE *stderr;
extern FILE *stdin;
int printf(const char *fmt, ...);
int fprintf(FILE *f, const char *fmt, ...);
int sprintf(char *buf, const char *fmt, ...);
int snprintf(char *buf, unsigned long n, const char *fmt, ...);
int scanf(const char *fmt, ...);
int sscanf(const char *s, const char *fmt, ...);
int puts(const char *s);
int putchar(int c);
int getchar(void);
int fputs(const char *s, FILE *f);
char *fgets(char *buf, int n, FILE *f);
int fflush(FILE *f);
FILE *fopen(const char *path, const char *mode);
int fclose(FILE *f);
unsigned long fread(void *p, unsigned long sz, unsigned long n, FILE *f);
unsigned long fwrite(const void *p, unsigned long sz, unsigned long n, FILE *f);
int fputc(int c, FILE *f);
int feof(FILE *f);
#endif
