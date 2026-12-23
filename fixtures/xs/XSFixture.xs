#define PERL_NO_GET_CONTEXT
#include "EXTERN.h"
#include "perl.h"
#include "XSUB.h"

static int
sign(int n)
{
    if (n < 0)
        return -1;
    if (n > 0)
        return 1;
    return 0;
}

static int
sum_to(int n)
{
    int total = 0;
    while (n > 0)
        total += n--;
    return total;
}

MODULE = Nacre::XSFixture  PACKAGE = Nacre::XSFixture

int
sign(n)
    int n

int
sum_to(n)
    int n
