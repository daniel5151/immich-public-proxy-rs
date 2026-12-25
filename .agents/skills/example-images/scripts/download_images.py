import os
import json
import random
import urllib.request
import urllib.error
from datetime import datetime, timedelta
from concurrent.futures import ThreadPoolExecutor
from PIL import Image
from PIL.TiffImagePlugin import IFDRational

# Locate target directory relative to this script
SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
TARGET_DIR = os.path.join(SCRIPT_DIR, "..", "resources", "downloaded")
LIST_URL = "https://picsum.photos/v2/list?limit=100"

random.seed(42)

FORMATS = ["jpg", "webp"]
SHAPES = [
    (600, 600), (800, 800), # Squares
    (800, 600), (1024, 768), (640, 480), # Landscape
    (600, 800), (480, 640), (768, 1024), # Portrait
]

CAMERA_DEVICES = [
    {"Make": "Apple", "Model": "iPhone 15 Pro", "LensModel": "iPhone 15 Pro back triple camera 6.86mm f/1.78"},
    {"Make": "Apple", "Model": "iPhone 14 Pro", "LensModel": "iPhone 14 Pro back triple camera 6.86mm f/1.78"},
    {"Make": "Sony", "Model": "ILCE-7M4", "LensModel": "FE 24-70mm F2.8 GM II"},
    {"Make": "Canon", "Model": "EOS R5", "LensModel": "RF 24-70mm F2.8 L IS USM"},
    {"Make": "Nikon", "Model": "Z 7II", "LensModel": "NIKKOR Z 24-70mm f/2.8 S"},
    {"Make": "Google", "Model": "Pixel 8 Pro", "LensModel": "Pixel 8 Pro back camera 6.9mm f/1.68"},
    {"Make": "Fujifilm", "Model": "X-T5", "LensModel": "XF16-55mmF2.8 R LM WR"}
]

LOCATIONS = [
    # (Lat, Lon)
    (48.8566, 2.3522),    # Paris, France
    (40.7128, -74.0060),  # New York, USA
    (35.6762, 139.6503),  # Tokyo, Japan
    (51.5074, -0.1278),   # London, UK
    (-33.8688, 151.2093), # Sydney, Australia
    (37.7749, -122.4194), # San Francisco, USA
    (41.8902, 12.4922),   # Rome, Italy
    (25.2048, 55.2708),   # Dubai, UAE
    (-22.9068, -43.1729), # Rio de Janeiro, Brazil
    (-1.2921, 36.8219)    # Nairobi, Kenya
]

def get_random_date():
    # Jan 1, 2025 to June 12, 2026
    start_date = datetime(2025, 1, 1)
    end_date = datetime(2026, 6, 12)
    delta = end_date - start_date
    random_days = random.randint(0, delta.days)
    random_seconds = random.randint(0, 86400)
    dt = start_date + timedelta(days=random_days, seconds=random_seconds)
    return dt.strftime("%Y:%m:%d %H:%M:%S")

def float_to_dms(val):
    abs_deg = abs(val)
    deg = int(abs_deg)
    min_float = (abs_deg - deg) * 60
    minute = int(min_float)
    sec_float = (min_float - minute) * 60
    
    deg_r = IFDRational(deg, 1)
    min_r = IFDRational(minute, 1)
    sec_r = IFDRational(int(round(sec_float * 10000)), 10000)
    return (deg_r, min_r, sec_r)

def apply_metadata_pillow(file_path, fmt):
    try:
        pil_fmt = "jpeg" if fmt.lower() == "jpg" else fmt
        
        with Image.open(file_path) as img:
            exif = img.getexif()
            
            device = random.choice(CAMERA_DEVICES)
            lat, lon = random.choice(LOCATIONS)
            date_str = get_random_date()
            
            lat += random.uniform(-0.01, 0.01)
            lon += random.uniform(-0.01, 0.01)
            
            f_number = random.choice([1.4, 1.8, 2.0, 2.8, 4.0, 5.6, 8.0])
            iso = random.choice([100, 200, 400, 800, 1600, 3200])
            exp_num, exp_den = random.choice([(1, 60), (1, 125), (1, 250), (1, 500), (1, 1000), (1, 30)])
            
            exif[271] = device["Make"]
            exif[272] = device["Model"]
            exif[306] = date_str
            
            exif[34665] = {
                36867: date_str,
                36868: date_str,
                33437: IFDRational(int(f_number * 10), 10),
                34855: iso,
                33434: IFDRational(exp_num, exp_den),
            }
            
            gps_data = {
                1: "N" if lat >= 0 else "S",
                2: float_to_dms(lat),
                3: "E" if lon >= 0 else "W",
                4: float_to_dms(lon),
            }
            exif[34853] = gps_data
            
            img.save(file_path, format=pil_fmt, exif=exif)
        return True
    except Exception as e:
        print(f"Pillow failed to tag {file_path}: {e}")
        return False

def download_and_metadata_image(img_info):
    img_id = img_info["id"]
    
    fmt = random.choice(FORMATS)
    width, height = random.choice(SHAPES)
    
    download_url = f"https://picsum.photos/id/{img_id}/{width}/{height}.{fmt}"
    target_path = os.path.join(TARGET_DIR, f"{img_id}.{fmt}")
    
    try:
        req = urllib.request.Request(
            download_url, 
            headers={'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)'}
        )
        with urllib.request.urlopen(req, timeout=15) as response:
            with open(target_path, 'wb') as f:
                f.write(response.read())
        
        meta_success = apply_metadata_pillow(target_path, fmt)
        if meta_success:
            print(f"Downloaded & tagged {img_id}.{fmt} ({width}x{height})")
        else:
            print(f"Downloaded {img_id}.{fmt} ({width}x{height}) but metadata tagging failed")
            
        return True
    except urllib.error.URLError as e:
        print(f"Failed to download image {img_id} from {download_url}: {e}")
        return False
    except Exception as e:
        print(f"Unexpected error downloading/tagging image {img_id}: {e}")
        return False

def main():
    os.makedirs(TARGET_DIR, exist_ok=True)
    
    for item in os.listdir(TARGET_DIR):
        if item.endswith((".jpg", ".webp")):
            try:
                os.remove(os.path.join(TARGET_DIR, item))
            except Exception as e:
                print(f"Could not remove old file {item}: {e}")
                
    print(f"Fetching image list from {LIST_URL}...")
    try:
        req = urllib.request.Request(
            LIST_URL,
            headers={'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)'}
        )
        with urllib.request.urlopen(req, timeout=15) as response:
            images = json.loads(response.read().decode('utf-8'))
    except Exception as e:
        print(f"Failed to fetch image list: {e}")
        return

    print(f"Found {len(images)} images in metadata. Starting download and tagging...")
    
    with ThreadPoolExecutor(max_workers=10) as executor:
        results = list(executor.map(download_and_metadata_image, images))
        
    successful = sum(1 for r in results if r)
    print(f"Finished. Successfully processed {successful}/{len(images)} images to {TARGET_DIR}.")

if __name__ == "__main__":
    main()
