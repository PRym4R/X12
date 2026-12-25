#include <ft2build.h>
#include FT_FREETYPE_H
#include <stdio.h>

// Emit 8x16 glyph cells indexed by Unicode scalar (Latin and Cyrillic).
int main(int argc, char **argv) {
    FT_Library library;
    FT_Face face;
    if (argc != 2 || FT_Init_FreeType(&library) ||
        FT_New_Face(library, argv[1], 0, &face) ||
        FT_Set_Pixel_Sizes(face, 0, 13)) return 1;
    for (int c=0; c<0x500; c++) {
        unsigned char rows[16]={0};
        if (FT_Load_Char(face,c==0x4ff ? 0x2116 : c,FT_LOAD_RENDER|FT_LOAD_TARGET_MONO)) return 2;
        FT_GlyphSlot g=face->glyph;
        for (int y=0; y<(int)g->bitmap.rows; y++)
            for (int x=0; x<(int)g->bitmap.width; x++) {
                int px=x+g->bitmap_left, py=y+12-g->bitmap_top;
                if (px>=0 && px<8 && py>=0 && py<16 &&
                    (g->bitmap.buffer[y*g->bitmap.pitch+x/8] & (128>>(x%8))))
                    rows[py]|=128>>px;
            }
        if (fwrite(rows,1,16,stdout)!=16) return 3;
    }
    return 0;
}

