package Nacre::Fixture::Forky;

# Children inherit the parent's coverage state and write their own run when
# they exit normally; a child that leaves via POSIX::_exit writes nothing.

use strict;
use warnings;
use POSIX ();

sub child_work {
    my ($n) = @_;
    my $acc = 0;
    for my $i (1 .. $n) {
        $acc += $i % 3 ? $i : -$i;
    }
    return $acc;
}

sub parent_only { return "parent" }

sub fork_and_wait {
    my ($mode) = @_;
    my $pid = fork;
    die "fork: $!" unless defined $pid;
    if ($pid == 0) {
        child_work(10);
        if ($mode eq "hard") {
            POSIX::_exit(0);
        }
        exit 0;
    }
    waitpid $pid, 0;
    return $? >> 8;
}

1;
