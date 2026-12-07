// Read a deep scanline EXR with OpenEXR itself and print it: "w h", then one
// line a pixel — its sample count and each sample's A B G R Z ZBack. The
// oracle `tests/deep_exr.rs` compares threers's own writer against.
#include <OpenEXR/ImfDeepFrameBuffer.h>
#include <OpenEXR/ImfDeepScanLineInputFile.h>
#include <OpenEXR/ImfHeader.h>
#include <OpenEXR/ImfPartType.h>
#include <Imath/ImathBox.h>
#include <cstdio>
#include <vector>

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    Imf::DeepScanLineInputFile file(argv[1]);
    const Imath::Box2i dw = file.header().dataWindow();
    const int w = dw.max.x - dw.min.x + 1, h = dw.max.y - dw.min.y + 1;
    std::vector<unsigned int> counts(w * h);
    const char* names[6] = {"A", "B", "G", "R", "Z", "ZBack"};
    std::vector<std::vector<float*>> ptrs(6, std::vector<float*>(w * h, nullptr));
    Imf::DeepFrameBuffer fb;
    fb.insertSampleCountSlice(Imf::Slice(Imf::UINT, (char*)counts.data(), sizeof(unsigned int), sizeof(unsigned int) * w));
    for (int c = 0; c < 6; c++)
        fb.insert(names[c], Imf::DeepSlice(Imf::FLOAT, (char*)ptrs[c].data(), sizeof(float*), sizeof(float*) * w, sizeof(float)));
    file.setFrameBuffer(fb);
    file.readPixelSampleCounts(dw.min.y, dw.max.y);
    std::vector<std::vector<float>> store(6);
    size_t total = 0;
    for (auto n : counts) total += n;
    for (int c = 0; c < 6; c++) {
        store[c].resize(total + 1);
        size_t at = 0;
        for (int i = 0; i < w * h; i++) { ptrs[c][i] = store[c].data() + at; at += counts[i]; }
    }
    file.readPixels(dw.min.y, dw.max.y);
    printf("%d %d\n", w, h);
    for (int i = 0; i < w * h; i++) {
        printf("%u", counts[i]);
        for (unsigned s = 0; s < counts[i]; s++)
            for (int c = 0; c < 6; c++) printf(" %.9g", ptrs[c][i][s]);
        printf("\n");
    }
    return 0;
}
