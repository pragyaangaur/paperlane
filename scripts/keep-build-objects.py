"""Keep one reviewed verifier's fresh scratch objects for independent replay."""
import errno
import os
from pathlib import Path
import runpy
import shutil
import sys
import tempfile
from contextlib import contextmanager


def main(prefix, subdirectory, destination, script, *arguments):
    destination = Path(destination).resolve()
    script = Path(script).resolve()
    temporary_directory = tempfile.TemporaryDirectory

    @contextmanager
    def keep_on_success(*args, **kwargs):
        # One reviewed verifier uses TemporaryDirectory() with no arguments.
        selected = not args and not kwargs if prefix == "@default" else kwargs.get("prefix") == prefix
        with temporary_directory(*args, **kwargs) as scratch:
            yield scratch
            if selected:
                objects = Path(scratch) / subdirectory
                if destination.exists() or destination.is_symlink():
                    raise FileExistsError(destination)
                if not objects.is_dir() or objects.is_symlink():
                    raise ValueError("Expected fresh build objects in " + str(objects))
                try:
                    os.rename(objects, destination)
                except OSError as error:
                    if error.errno != errno.EXDEV:
                        raise
                    # Some hosted runners mount the checkout and temp separately.
                    # Expose the object tree only after the full copy succeeds.
                    with temporary_directory(dir=destination.parent) as staging:
                        copy = Path(staging) / "objects"
                        shutil.copytree(objects, copy, symlinks=True)
                        os.rename(copy, destination)

    tempfile.TemporaryDirectory = keep_on_success
    sys.path[0] = str(script.parent)
    sys.argv = [str(script), *arguments]
    runpy.run_path(str(script), run_name="__main__")


if __name__ == "__main__":
    main(*sys.argv[1:])
