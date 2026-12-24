#!/usr/bin/env perl
# Print the licences of everything linked into the nacre binary: nacre, the
# crates it uses on the given target, Rust's standard library and musl.
#
#   packaging/third-party.pl x86_64-unknown-linux-musl > copyright
use strict;
use warnings;
use File::Basename qw(dirname);
use JSON::PP;

my $target = shift // die "usage: $0 <target>\n";
my $root = dirname(__FILE__) . "/..";

sub slurp {
    my $file = shift;
    open my $fh, "<", $file or die "$file: $!\n";
    local $/;
    my $text = <$fh>;
    $text =~ s/\s*\z/\n/;
    return $text;
}

my $json = do {
    open my $fh, "-|", "cargo", "metadata", "--locked", "--format-version=1",
        "--filter-platform=$target", "--manifest-path=$root/Cargo.toml"
        or die "cargo: $!\n";
    local $/;
    <$fh>;
};
my $meta = decode_json($json);
my %package = map { $_->{id} => $_ } @{ $meta->{packages} };
my %node    = map { $_->{id} => $_ } @{ $meta->{resolve}{nodes} };

# Normal dependencies only: build and dev dependencies aren't in the binary.
my (%seen, @queue);
my $self = $meta->{resolve}{root};
@queue = ($self);
while (defined(my $id = shift @queue)) {
    next if $seen{$id}++;
    for my $dep (@{ $node{$id}{deps} }) {
        push @queue, $dep->{pkg} if grep !defined $_->{kind}, @{ $dep->{dep_kinds} };
    }
}
delete $seen{$self};

my $rule = "-" x 72 . "\n";
print "nacre: https://github.com/jtk18/nacre\n\n", slurp("$root/LICENSE");
print "\n${rule}The Vim and Neovim reports' scripts\n\n",
    slurp("$root/src/nacre/report/assets/LICENSE-simplecov-vim");

for my $p (sort { $a->{name} cmp $b->{name} || $a->{version} cmp $b->{version} } @package{ keys %seen }) {
    my $dir = dirname($p->{manifest_path});
    my @files = sort grep -f, glob "\Q$dir\E/{LICEN[CS]E,COPYING,NOTICE,UNLICENSE,COPYRIGHT}*";
    push @files, glob "\Q$dir\E/c_src/*/v*/LICENSE"; # mimalloc itself
    # Dual-licensed crates ship a file for each; the MIT one is enough.
    my @mit = grep /MIT/, @files;
    @files = (@mit, grep m{NOTICE|/c_src/}, @files) if @mit && ($p->{license} // "") =~ /\bMIT\b/;
    die "$p->{name} $p->{version} ships no licence file\n" unless @files;
    print "\n$rule$p->{name} $p->{version} (", $p->{license} // "see below", ")\n\n";
    my %printed;
    print join "\n", grep !$printed{$_}++, map slurp($_), @files;
}

my $mit = slurp("$root/LICENSE");
$mit =~ s/\A.*?(?=Permission is hereby)//s;
print "\n${rule}Rust standard library (MIT OR Apache-2.0)\n\n",
    "Copyright (c) The Rust Project Contributors\n\n$mit";
print "\n${rule}musl libc (MIT)\n\n",
    "Copyright (c) 2005-2020 Rich Felker, et al.\n\n$mit";
