// Same entry as desktop-package's shell shim, with a Mach-O main executable for codesign.
#import <Foundation/Foundation.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
    @autoreleasepool {
        NSString *root = [NSBundle.mainBundle.resourcePath stringByAppendingPathComponent:@"oneiron"];
        NSString *node = [root stringByAppendingPathComponent:@"node/bin/node"];
        NSString *launch = [root stringByAppendingPathComponent:@"scripts/desktop-package/launch.mjs"];
        int first = argc > 1 && strncmp(argv[1], "-psn_", 5) == 0 ? 2 : 1;
        char *args[argc + 2];
        args[0] = (char *)node.fileSystemRepresentation;
        args[1] = (char *)launch.fileSystemRepresentation;
        memcpy(args + 2, argv + first, (argc - first + 1) * sizeof(char *));
        execv(args[0], args);
        perror("Oneiron: execv node");
        return 1;
    }
}
